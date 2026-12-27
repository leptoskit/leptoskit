//! The settings of a terminal app on macOS. A macOS app with windows uses the
//! Swift plugin instead.

use leptoskit_bridge::Error;
use objc2_app_kit::NSWorkspace;

use crate::Announcement;
use crate::Settings;

pub(super) fn snapshot() -> Settings {
	let workspace = NSWorkspace::sharedWorkspace();

	Settings {
		screen_reader: Some(workspace.isVoiceOverEnabled()),
		reduce_motion: Some(workspace.accessibilityDisplayShouldReduceMotion()),
		bold_text: None,
		increase_contrast: Some(workspace.accessibilityDisplayShouldIncreaseContrast()),
		reduce_transparency: Some(workspace.accessibilityDisplayShouldReduceTransparency()),
		text_scale: None,
	}
}

pub(super) fn announce(_announcement: &Announcement) -> Result<(), Error> {
	Err(Error::Unavailable)
}
