//! The settings and announcements of Linux, Windows, and terminal apps.
//!
//! Linux reads the settings from the desktop's settings portal and the
//! accessibility bus, and Windows from its system parameters. Announcements go
//! out through the app's window: GTK's on Linux, a UI Automation notification
//! on Windows. A terminal app has no window to speak from, so it reads the
//! settings and answers `Unavailable` to an announcement.

use leptoskit_bridge::Bytes;
use leptoskit_bridge::Error;
use leptoskit_bridge::MethodId;
use leptoskit_bridge::Plugin;

use crate::ANNOUNCE;
use crate::Announcement;
use crate::NAME;
use crate::SNAPSHOT;
use crate::Settings;

#[cfg(target_os = "linux")]
#[path = "desktop/linux.rs"]
mod platform;
#[cfg(target_os = "macos")]
#[path = "desktop/macos.rs"]
mod platform;
#[cfg(target_os = "windows")]
#[path = "desktop/windows.rs"]
mod platform;

/// Reads the current settings. On Linux this asks the session bus and can
/// block for a moment, so call it off the UI thread there.
#[must_use]
pub fn snapshot() -> Settings {
	platform::snapshot()
}

/// Has a screen reader say `announcement` through the app's window. Succeeds
/// when no screen reader is running.
///
/// On Windows, call it on the thread that owns the window.
///
/// # Errors
/// [`Error::Unavailable`] when the process shows no window, or its GTK is
/// older than 4.14.
pub fn announce(announcement: &Announcement) -> Result<(), Error> {
	platform::announce(announcement)
}

/// The plugin the generated Linux, Windows, and terminal apps install.
#[derive(Debug, Default)]
pub struct Accessibility;

impl Plugin for Accessibility {
	fn name(&self) -> &'static str {
		NAME
	}

	fn methods(&self) -> &'static [MethodId] {
		&[SNAPSHOT, ANNOUNCE]
	}

	fn invoke(&mut self, method: MethodId, payload: Bytes) -> Result<Bytes, Error> {
		match method {
			SNAPSHOT if payload.is_empty() => snapshot().encode(),
			SNAPSHOT => Err(Error::InvalidArgument),
			ANNOUNCE => {
				announce(&Announcement::decode(&payload)?)?;
				Ok(Bytes::new())
			}
			_ => Err(Error::Unavailable),
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::WAIT_FOR_CHANGE;

	#[test]
	fn requests_are_checked_before_the_system_is_asked() {
		let mut plugin = Accessibility;
		assert_eq!(plugin.name(), NAME);
		assert_eq!(
			plugin.invoke(SNAPSHOT, Bytes::from_static(&[0])),
			Err(Error::InvalidArgument)
		);
		assert_eq!(
			plugin.invoke(ANNOUNCE, Bytes::new()),
			Err(Error::InvalidArgument)
		);
		assert_eq!(
			plugin.invoke(WAIT_FOR_CHANGE, Bytes::new()),
			Err(Error::Unavailable)
		);
	}

	#[test]
	fn a_process_without_a_window_reads_settings_and_cannot_speak() {
		let mut plugin = Accessibility;
		let reply = plugin.invoke(SNAPSHOT, Bytes::new()).unwrap();
		Settings::decode(&reply).unwrap();
		let hello = Announcement {
			text: "Hello".into(),
			urgency: crate::Urgency::Polite,
		};
		assert_eq!(
			plugin.invoke(ANNOUNCE, hello.encode().unwrap()),
			Err(Error::Unavailable)
		);
	}
}
