//! The apps on a device, and finding one by the name people call it.

use std::collections::BTreeSet;
use std::process::Command;
use std::time::Duration;

use super::Application;
use super::Error;
use super::ExecutionContext;
use super::StepValue;
use super::Target;
use super::TargetKind;
use super::android;
use super::device;
use super::remote::Remote;
use super::remote::ssh_exec_command;
use super::snapshot;
use super::tools;

const MAC_APPS: &str = include_str!("mac_apps.js");

/// Apps an error lists when none has the name.
const MAX_LISTED: usize = 40;

/// One app that can be opened.
#[derive(Debug, Clone, PartialEq, Eq)]
struct App {
	/// Its bundle id or package.
	identifier: String,
	/// The name under its icon.
	name: Option<String>,
}

impl App {
	/// Whether `wanted`, in lowercase, is what the app is called.
	fn is_called(&self, wanted: &str) -> bool {
		self.name
			.as_ref()
			.is_some_and(|name| name.to_lowercase() == wanted)
	}

	/// Whether a part of the identifier is `wanted`: `dev.example.my_app` for
	/// "my app".
	fn has_part(&self, wanted: &str) -> bool {
		let wanted = letters(wanted);
		self.identifier
			.split('.')
			.any(|part| letters(part) == wanted)
	}

	/// Whether `wanted` is somewhere in the name or, across its parts, in the
	/// identifier: "Trail Notes" is `dev.example.trail.notes`.
	fn mentions(&self, wanted: &str) -> bool {
		self.shown().to_lowercase().contains(wanted)
			|| letters(&self.identifier).contains(&letters(wanted))
	}

	fn shown(&self) -> String {
		match &self.name {
			Some(name) => format!("{name}  {}", self.identifier),
			None => self.identifier.clone(),
		}
	}
}

impl ExecutionContext {
	/// Lists the apps on the device, one on each line.
	pub(super) fn list_apps(&mut self) -> Result<StepValue, Error> {
		let apps = installed(
			&self.target,
			self.remote.as_ref(),
			self.tool_timeout(),
			&mut self.android_cache,
		)?;
		let lines: Vec<String> = apps.iter().map(App::shown).collect();
		Ok(StepValue::text(lines.join("\n")))
	}

	/// Opens an app. On a Mac the steps after it are for this app, unless the
	/// document names one.
	pub(super) fn open_app(&mut self, given: &str) -> Result<StepValue, Error> {
		let identifier = self.app_identifier(given)?;
		let opened = device::open_app_with_cache(
			&self.target,
			self.remote.as_ref(),
			&identifier,
			self.tool_timeout(),
			&mut self.android_cache,
		)?;

		if self.follows_app && self.target.kind == TargetKind::Macos {
			self.turn_to(Application::from_short(&identifier))?;
		}

		Ok(StepValue::text(opened))
	}

	/// Leaves the session with one app for that with another.
	fn turn_to(&mut self, application: Application) -> Result<(), Error> {
		if self.target.application.as_ref() == Some(&application) {
			return self.remember_application();
		}

		if let Some(driver) = self.driver.take() {
			driver.close(None)?;
		}

		self.tunnel = None;
		self.refs = None;
		self.motion = None;
		self.seen = None;
		self.target.application = Some(application);
		self.remember_application()
	}

	/// Takes the app that the last command on this computer used, if the target
	/// says none.
	pub(super) fn recall_application(&mut self) {
		if self.target.application.is_none() && self.target.kind.is_desktop() {
			self.target.application = snapshot::last_application(&self.target);
		}
	}

	/// Replaces the app's name in the target by its id.
	pub(super) fn name_application(&mut self) -> Result<(), Error> {
		if let Some(Application::Identifier(name)) = &self.target.application {
			let name = name.clone();
			let identifier = self.app_identifier(&name)?;
			self.target.application = Some(Application::Identifier(identifier));
		}

		Ok(())
	}

	/// Keeps the app of a computer for the commands that follow.
	pub(super) fn remember_application(&self) -> Result<(), Error> {
		match &self.target.application {
			Some(application) if self.target.kind.is_desktop() => {
				snapshot::save_application(&self.target, application)
			}
			_ => Ok(()),
		}
	}

	/// The identifier of the app that `given` names: itself when it is one
	/// already, or that of the app with this name.
	pub(super) fn app_identifier(&mut self, given: &str) -> Result<String, Error> {
		if !is_a_name(given) {
			return Ok(given.to_owned());
		}

		match self.target.kind {
			TargetKind::IosSimulator | TargetKind::Android => {
				let apps = installed(
					&self.target,
					self.remote.as_ref(),
					self.tool_timeout(),
					&mut self.android_cache,
				)?;
				named(&apps, given)
			}
			TargetKind::Macos => self.mac_app_identifier(given),
			_ => Ok(given.to_owned()),
		}
	}

	fn mac_app_identifier(&self, name: &str) -> Result<String, Error> {
		let apps = mac_apps(self.remote.as_ref(), Some(name), self.tool_timeout());

		if apps.is_err() && self.remote.is_none() {
			// Appium can run on a Mac that this machine can't ask.
			return Ok(name.to_owned());
		}

		named(&apps?, name)
	}
}

/// The letters and digits of a name, in lowercase.
fn letters(text: &str) -> String {
	text.chars()
		.filter(|letter| letter.is_alphanumeric())
		.collect::<String>()
		.to_lowercase()
}

/// Bundle ids and packages have dots, paths have slashes, and names neither.
fn is_a_name(given: &str) -> bool {
	!given.trim().is_empty() && !given.contains(['.', '/', '\\'])
}

fn installed(
	target: &Target,
	remote: Option<&Remote>,
	timeout: Duration,
	cache: &mut device::AndroidCache,
) -> Result<Vec<App>, Error> {
	if target.kind == TargetKind::Macos {
		return mac_apps(remote, None, timeout).map(sorted);
	}

	let device = target
		.device
		.as_deref()
		.ok_or_else(|| Error::Configuration("this needs target.device".to_owned()))?;

	let apps = match target.kind {
		TargetKind::IosSimulator => {
			let mut command = tools::simctl_command(remote, &["listapps", device], &[])?;
			let listing = tools::run_checked(remote, "simctl", &mut command, timeout)?.stdout;
			simulator_apps(&listing)
		}
		TargetKind::Android => {
			if cache.instance(remote, device, timeout)?.is_some() {
				let mut command =
					tools::adb_shell_command(remote, device, &["pm", "list", "packages"])?;
				let listing = tools::run_checked(remote, "adb", &mut command, timeout)?;
				return Ok(sorted(
					listing
						.stdout
						.lines()
						.filter_map(|line| line.trim().strip_prefix("package:"))
						.filter(|id| *id != "android")
						.map(|id| App {
							identifier: id.into(),
							name: None,
						})
						.collect(),
				));
			}
			if let Ok(listing) = android::apps(remote, device, timeout) {
				return Ok(sorted(android_apps(&listing)));
			}

			let mut command = tools::adb_shell_command(
				remote,
				device,
				&[
					"cmd",
					"package",
					"query-activities",
					"--brief",
					"--components",
					"-a",
					"android.intent.action.MAIN",
					"-c",
					"android.intent.category.LAUNCHER",
				],
			)?;
			let listing = tools::run_checked(remote, "adb", &mut command, timeout)?.stdout;
			android_packages(&listing)
		}
		kind => {
			return Err(Error::Configuration(format!(
				"apps are listed on Android devices, iOS simulators, and Macs, not on {}",
				kind.as_str()
			)));
		}
	};
	Ok(sorted(apps))
}

fn sorted(mut apps: Vec<App>) -> Vec<App> {
	apps.sort_by_key(|app| app.shown().to_lowercase());
	apps
}

fn named(apps: &[App], given: &str) -> Result<String, Error> {
	let wanted = given.trim().to_lowercase();
	// From the surest sign to the vaguest.
	let signs: [&dyn Fn(&App) -> bool; 3] = [
		&|app| app.is_called(&wanted),
		&|app| app.has_part(&wanted),
		&|app| app.mentions(&wanted),
	];
	let close: Vec<&App> = signs
		.iter()
		.map(|sign| apps.iter().filter(|app| sign(app)).collect::<Vec<_>>())
		.find(|found| !found.is_empty())
		.unwrap_or_default();

	match close.as_slice() {
		[app] => Ok(app.identifier.clone()),
		[] => Err(Error::Configuration(format!(
			"no app here is called {given:?}; there are {}",
			listed(&apps.iter().collect::<Vec<_>>())
		))),
		_ => Err(Error::Configuration(format!(
			"{given:?} can mean several apps here; use the id of the one you mean: {}",
			listed(&close)
		))),
	}
}

fn listed(apps: &[&App]) -> String {
	let text = apps
		.iter()
		.take(MAX_LISTED)
		.map(|app| match &app.name {
			Some(name) => format!("{name} ({})", app.identifier),
			None => app.identifier.clone(),
		})
		.collect::<Vec<_>>()
		.join(", ");

	if apps.len() > MAX_LISTED {
		format!("{text} and {} more", apps.len() - MAX_LISTED)
	} else {
		text
	}
}

/// Reads `simctl listapps`, a property list in the old text format: an entry
/// for each bundle id, with a key on each line.
fn simulator_apps(listing: &str) -> Vec<App> {
	let mut apps: Vec<App> = Vec::new();

	for line in listing.lines() {
		let Some((key, value)) = line.split_once(" = ") else {
			continue;
		};
		let value = value.trim();

		if value == "{" {
			// Entries are indented once, and what they nest further.
			if line.starts_with("    ") && !line.starts_with("     ") {
				apps.push(App {
					identifier: unquoted(key.trim()),
					name: None,
				});
			}

			continue;
		}

		let value = value.trim_end_matches(';');

		match key.trim() {
			"CFBundleDisplayName" => {
				if let Some(app) = apps.last_mut() {
					app.name = Some(unquoted(value));
				}
			}
			// What runs behind the screen has a name too, but no icon.
			"Path" if value.contains("/System/Library/CoreServices/") => {
				apps.pop();
			}
			_ => {}
		}
	}

	// These two have no icon to tap: the home screen itself, and what drives
	// the taps.
	apps.retain(|app| {
		app.identifier != "com.apple.springboard" && !app.identifier.ends_with(".xctrunner")
	});
	apps
}

/// A string of an old property list: quoted when it isn't one plain word, and
/// with everything outside ASCII as `\U2019`.
fn unquoted(text: &str) -> String {
	let text = text
		.strip_prefix('"')
		.and_then(|text| text.strip_suffix('"'))
		.unwrap_or(text);
	let mut units: Vec<u16> = Vec::new();
	let mut rest = text;

	while let Some(letter) = rest.chars().next() {
		rest = &rest[letter.len_utf8()..];

		if letter != '\\' {
			units.extend(letter.encode_utf16(&mut [0; 2]).iter());
			continue;
		}

		let code = rest
			.strip_prefix('U')
			.and_then(|rest| rest.get(..4))
			.and_then(|digits| u16::from_str_radix(digits, 16).ok());

		if let Some(code) = code {
			units.push(code);
			rest = &rest[5..];
		} else if let Some(escaped) = rest.chars().next() {
			units.extend(escaped.encode_utf16(&mut [0; 2]).iter());
			rest = &rest[escaped.len_utf8()..];
		}
	}

	String::from_utf16_lossy(&units)
}

/// Reads the helper's list: a package, a tab, and a name on each line. An app
/// with two icons is there twice, and is called what the first one says.
fn android_apps(listing: &str) -> Vec<App> {
	let mut apps: Vec<App> = Vec::new();

	for (package, name) in listing.lines().filter_map(|line| line.split_once('\t')) {
		if !apps.iter().any(|app| app.identifier == package) {
			apps.push(App {
				identifier: package.to_owned(),
				name: Some(name.trim().to_owned()).filter(|name| !name.is_empty()),
			});
		}
	}

	apps
}

/// Reads the launcher's activities, one `package/.Activity` on each line. The
/// names under the icons aren't there.
fn android_packages(listing: &str) -> Vec<App> {
	listing
		.lines()
		.map(str::trim)
		.filter(|line| !line.contains(' '))
		.filter_map(|line| line.split_once('/'))
		.map(|(package, _)| package.to_owned())
		.collect::<BTreeSet<_>>()
		.into_iter()
		.map(|identifier| App {
			identifier,
			name: None,
		})
		.collect()
}

/// The apps of a Mac, or only the one called `name` if there is one.
fn mac_apps(
	remote: Option<&Remote>,
	name: Option<&str>,
	timeout: Duration,
) -> Result<Vec<App>, Error> {
	let arguments: Vec<String> = ["-l", "JavaScript", "-e", MAC_APPS]
		.into_iter()
		.chain(name.map(str::trim))
		.map(str::to_owned)
		.collect();

	let mut command = if let Some(remote) = remote {
		ssh_exec_command(remote, &[], "osascript", &arguments)?
	} else {
		let mut command = Command::new("osascript");
		command.args(arguments);
		command
	};

	let listing = tools::run_checked(remote, "osascript", &mut command, timeout)?.stdout;

	Ok(listing
		.lines()
		.filter_map(|line| line.split_once('\t'))
		.map(|(identifier, name)| App {
			identifier: identifier.to_owned(),
			name: Some(name.to_owned()),
		})
		.collect())
}

#[cfg(test)]
mod tests {
	use super::*;

	const LISTING: &str = r#"{
    "com.apple.Preferences" =     {
        ApplicationType = System;
        Bundle = "file:///Applications/Preferences.app/";
        CFBundleDisplayName = Settings;
        CFBundleIdentifier = "com.apple.Preferences";
        CFBundleName = Settings;
        GroupContainers =         {
            "group.example" = "file:///private/var/";
        };
        SBAppTags =         (
        );
    };
    "com.apple.mobilesafari" =     {
        CFBundleDisplayName = Safari;
        CFBundleName = MobileSafari;
    };
    "com.apple.springboard" =     {
        CFBundleDisplayName = SpringBoard;
    };
    "com.apple.assistivetouchd" =     {
        CFBundleDisplayName = AssistiveTouch;
        Path = "/Runtimes/iOS 27.3.simruntime/RuntimeRoot/System/Library/CoreServices/AssistiveTouch.app";
    };
    "com.example.lena" =     {
        CFBundleDisplayName = "Lena\U2019s \"Caf\U00e9\"";
    };
}
"#;

	#[test]
	fn a_simulators_apps_are_found_by_name() {
		let apps = simulator_apps(LISTING);
		assert_eq!(apps.len(), 3);
		assert_eq!(named(&apps, "settings").unwrap(), "com.apple.Preferences");
		assert_eq!(named(&apps, "Safari").unwrap(), "com.apple.mobilesafari");
		assert_eq!(apps[2].name.as_deref(), Some("Lena’s \"Café\""));

		let missing = named(&apps, "Chess").unwrap_err().to_string();
		assert!(
			missing.contains("Settings (com.apple.Preferences)"),
			"{missing}"
		);
	}

	#[test]
	fn an_android_app_is_found_by_its_name_or_a_part_of_its_package() {
		let apps = android_apps(
			"com.android.settings\tSettings\ncom.google.android.apps.docs\tDrive\n\
			 com.google.android.apps.messaging\tMessages\n\
			 com.google.android.apps.youtube.music\tYT Music\n\
			 com.google.android.youtube\tYouTube\ndev.example.trail_notes\tMeine Wege\n\
			 dev.example.trail_notes\tMeine Karten\n",
		);
		assert_eq!(apps.len(), 6);

		for (name, package) in [
			("settings", "com.android.settings"),
			("Drive", "com.google.android.apps.docs"),
			("YouTube", "com.google.android.youtube"),
			("YT Music", "com.google.android.apps.youtube.music"),
			("YouTube Music", "com.google.android.apps.youtube.music"),
			("Meine Wege", "dev.example.trail_notes"),
			("Trail Notes", "dev.example.trail_notes"),
		] {
			assert_eq!(named(&apps, name).unwrap(), package, "{name}");
		}

		let several = named(&apps, "google").unwrap_err().to_string();
		assert!(several.contains("several apps"), "{several}");
	}

	#[test]
	fn without_names_android_apps_go_by_their_packages() {
		let apps = android_packages(
			"3 activities found:\n  com.android.settings/.Settings\n  \
			 dev.example.trail_notes/.MainActivity\n  dev.example.trail_notes/.Second\n",
		);
		let shown: Vec<String> = apps.iter().map(App::shown).collect();

		assert_eq!(shown, ["com.android.settings", "dev.example.trail_notes"]);
		assert_eq!(named(&apps, "Settings").unwrap(), "com.android.settings");
	}

	#[test]
	fn ids_and_paths_are_not_names() {
		assert!(is_a_name("Settings"));
		assert!(is_a_name("System Settings"));
		assert!(!is_a_name("com.apple.Preferences"));
		assert!(!is_a_name("/Applications/Chess.app"));
	}

	#[cfg(target_os = "macos")]
	#[test]
	fn a_mac_knows_its_apps_by_name() {
		let patience = Duration::from_secs(20);
		let finder = mac_apps(None, Some("finder"), patience).unwrap();
		assert_eq!(named(&finder, "finder").unwrap(), "com.apple.finder");

		let all = mac_apps(None, Some("no such app"), patience).unwrap();
		assert_eq!(all, mac_apps(None, None, patience).unwrap());
		assert_eq!(named(&all, "TextEdit").unwrap(), "com.apple.TextEdit");
		assert!(named(&all, "no such app").is_err());
	}
}
