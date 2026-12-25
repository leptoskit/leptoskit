//! The apps on a device, and finding one by the name people call it.

use std::collections::BTreeSet;
use std::process::Command;
use std::time::Duration;

use super::Error;
use super::ExecutionContext;
use super::StepValue;
use super::Target;
use super::TargetKind;
use super::remote::Remote;
use super::tools;

/// Apps an error lists when none has the name.
const MAX_LISTED: usize = 40;

/// One app that can be opened.
#[derive(Debug, Clone, PartialEq, Eq)]
struct App {
	/// Its bundle id or package.
	identifier: String,
	/// The name under its icon. `adb` doesn't tell that one, so on Android it is
	/// known for [`COMMON`] apps only.
	name: Option<String>,
}

/// The names of widespread Android apps whose package says something else.
const COMMON: &[(&str, &str)] = &[
	("com.android.camera2", "Camera"),
	("com.android.dialer", "Phone"),
	("com.android.documentsui", "Files"),
	("com.android.messaging", "Messages"),
	("com.android.mms", "Messages"),
	("com.android.vending", "Play Store"),
	("com.google.android.GoogleCamera", "Camera"),
	("com.google.android.apps.docs", "Drive"),
	("com.google.android.apps.docs.editors.docs", "Docs"),
	("com.google.android.apps.docs.editors.sheets", "Sheets"),
	("com.google.android.apps.docs.editors.slides", "Slides"),
	("com.google.android.apps.messaging", "Messages"),
	("com.google.android.apps.nbu.files", "Files by Google"),
	("com.google.android.apps.safetyhub", "Safety"),
	("com.google.android.apps.tachyon", "Meet"),
	("com.google.android.apps.walletnfcrel", "Wallet"),
	("com.google.android.apps.youtube.music", "YouTube Music"),
	("com.google.android.dialer", "Phone"),
	("com.google.android.documentsui", "Files"),
	("com.google.android.gm", "Gmail"),
	("com.google.android.googlequicksearchbox", "Google"),
	("com.google.android.keep", "Keep Notes"),
	("com.google.android.youtube", "YouTube"),
	("com.samsung.android.app.contacts", "Contacts"),
	("com.samsung.android.calendar", "Calendar"),
	("com.samsung.android.dialer", "Phone"),
	("com.samsung.android.messaging", "Messages"),
	("com.sec.android.app.camera", "Camera"),
	("com.sec.android.app.clockpackage", "Clock"),
	("com.sec.android.app.myfiles", "My Files"),
	("com.sec.android.app.sbrowser", "Samsung Internet"),
	("com.sec.android.gallery3d", "Gallery"),
];

impl App {
	/// Whether `wanted`, in lowercase, is what the app is called.
	fn is_called(&self, wanted: &str) -> bool {
		self.name
			.as_ref()
			.is_some_and(|name| name.to_lowercase() == wanted)
	}

	/// Whether a part of the identifier is `wanted`: `dev.example.my_app` for
	/// "my app", and `com.android.settings`, which has no other name there.
	fn has_part(&self, wanted: &str) -> bool {
		let plain = |text: &str| {
			text.chars()
				.filter(|letter| letter.is_alphanumeric())
				.collect::<String>()
				.to_lowercase()
		};
		let wanted = plain(wanted);
		self.identifier.split('.').any(|part| plain(part) == wanted)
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
	pub(super) fn list_apps(&self) -> Result<StepValue, Error> {
		let apps = installed(&self.target, self.remote.as_ref(), self.tool_timeout())?;
		let lines: Vec<String> = apps.iter().map(App::shown).collect();
		Ok(StepValue::text(lines.join("\n")))
	}

	/// The identifier of the app that `given` names: itself when it is one
	/// already, or that of the app with this name.
	pub(super) fn app_identifier(&self, given: &str) -> Result<String, Error> {
		if !is_a_name(given) {
			return Ok(given.to_owned());
		}

		match self.target.kind {
			TargetKind::IosSimulator | TargetKind::Android => {
				let apps = installed(&self.target, self.remote.as_ref(), self.tool_timeout())?;
				named(&apps, given)
			}
			TargetKind::Macos if self.remote.is_none() => {
				Ok(mac_identifier(given, self.tool_timeout()).unwrap_or_else(|| given.to_owned()))
			}
			_ => Ok(given.to_owned()),
		}
	}
}

/// Bundle ids and packages have dots, paths have slashes, and names neither.
fn is_a_name(given: &str) -> bool {
	!given.trim().is_empty() && !given.contains(['.', '/', '\\'])
}

fn installed(
	target: &Target,
	remote: Option<&Remote>,
	timeout: Duration,
) -> Result<Vec<App>, Error> {
	let device = target
		.device
		.as_deref()
		.ok_or_else(|| Error::Configuration("this needs target.device".to_owned()))?;

	let mut apps = match target.kind {
		TargetKind::IosSimulator => {
			let mut command = tools::simctl_command(remote, &["listapps", device], &[])?;
			let listing = tools::run_checked(remote, "simctl", &mut command, timeout)?.stdout;
			simulator_apps(&listing)
		}
		TargetKind::Android => {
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
			android_apps(&listing)
		}
		kind => {
			return Err(Error::Configuration(format!(
				"apps are listed on Android devices and iOS simulators, not on {}",
				kind.as_str()
			)));
		}
	};
	apps.sort_by_key(|app| app.shown().to_lowercase());
	Ok(apps)
}

fn named(apps: &[App], given: &str) -> Result<String, Error> {
	let wanted = given.trim().to_lowercase();
	// From the surest sign to the vaguest.
	let signs: [&dyn Fn(&App) -> bool; 3] = [
		&|app| app.is_called(&wanted),
		&|app| app.has_part(&wanted),
		&|app| app.shown().to_lowercase().contains(&wanted),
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

/// Reads the launcher's activities, one `package/.Activity` on each line.
fn android_apps(listing: &str) -> Vec<App> {
	listing
		.lines()
		.map(str::trim)
		.filter(|line| !line.contains(' '))
		.filter_map(|line| line.split_once('/'))
		.map(|(package, _)| package.to_owned())
		.collect::<BTreeSet<_>>()
		.into_iter()
		.map(|identifier| App {
			name: COMMON
				.iter()
				.find(|(package, _)| *package == identifier)
				.map(|(_, name)| (*name).to_owned()),
			identifier,
		})
		.collect()
}

/// Asks this Mac for the bundle id behind an app's name, without opening it.
fn mac_identifier(name: &str, timeout: Duration) -> Option<String> {
	let mut command = Command::new("osascript");
	command.args([
		"-e",
		"on run argv",
		"-e",
		"id of application (item 1 of argv)",
		"-e",
		"end run",
		name,
	]);
	let output = tools::run_checked(None, "osascript", &mut command, timeout).ok()?;
	Some(output.stdout.trim().to_owned()).filter(|id| !id.is_empty())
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
	fn an_android_app_is_found_by_a_part_of_its_package() {
		let apps = android_apps(
			"5 activities found:\ncom.android.settings/.Settings\ncom.google.android.\
			 deskclock/com.android.deskclock.DeskClock\ncom.android.chrome/com.google.android.apps.\
			 chrome.Main\ncom.google.android.apps.messaging/.ui.ConversationListActivity\n\
			 dev.example.trail_notes/.MainActivity\n",
		);
		assert_eq!(named(&apps, "Settings").unwrap(), "com.android.settings");
		assert_eq!(named(&apps, "Chrome").unwrap(), "com.android.chrome");
		assert_eq!(
			named(&apps, "Clock").unwrap(),
			"com.google.android.deskclock"
		);
		assert_eq!(
			named(&apps, "Messages").unwrap(),
			"com.google.android.apps.messaging"
		);
		assert_eq!(
			named(&apps, "Trail Notes").unwrap(),
			"dev.example.trail_notes"
		);

		let several = named(&apps, "google").unwrap_err().to_string();
		assert!(several.contains("several apps"), "{several}");
	}

	#[test]
	fn ids_and_paths_are_not_names() {
		assert!(is_a_name("Settings"));
		assert!(is_a_name("System Settings"));
		assert!(!is_a_name("com.apple.Preferences"));
		assert!(!is_a_name("/Applications/Chess.app"));
	}
}
