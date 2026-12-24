//! Settings from the system parameters and the registry, and announcements as
//! UI Automation notifications.

// Reason: the Win32 and UI Automation calls are unsafe functions.
#![allow(unsafe_code)]
// Reason: `implement` writes this code.
#![allow(clippy::inline_always, clippy::ref_as_ptr)]

use leptoskit_bridge::Error;
use windows::Win32::Foundation::E_NOINTERFACE;
use windows::Win32::Foundation::HWND;
use windows::Win32::Foundation::LPARAM;
use windows::Win32::System::Registry::HKEY_CURRENT_USER;
use windows::Win32::System::Registry::RRF_RT_REG_DWORD;
use windows::Win32::System::Registry::RegGetValueW;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Accessibility::HCF_HIGHCONTRASTON;
use windows::Win32::UI::Accessibility::HIGHCONTRASTW;
use windows::Win32::UI::Accessibility::IRawElementProviderSimple;
use windows::Win32::UI::Accessibility::IRawElementProviderSimple_Impl;
use windows::Win32::UI::Accessibility::NotificationKind_Other;
use windows::Win32::UI::Accessibility::NotificationProcessing_All;
use windows::Win32::UI::Accessibility::NotificationProcessing_ImportantAll;
use windows::Win32::UI::Accessibility::ProviderOptions;
use windows::Win32::UI::Accessibility::ProviderOptions_ServerSideProvider;
use windows::Win32::UI::Accessibility::ProviderOptions_UseComThreading;
use windows::Win32::UI::Accessibility::UIA_PATTERN_ID;
use windows::Win32::UI::Accessibility::UIA_PROPERTY_ID;
use windows::Win32::UI::Accessibility::UiaHostProviderFromHwnd;
use windows::Win32::UI::Accessibility::UiaRaiseNotificationEvent;
use windows::Win32::UI::Input::KeyboardAndMouse::GetActiveWindow;
use windows::Win32::UI::WindowsAndMessaging::EnumThreadWindows;
use windows::Win32::UI::WindowsAndMessaging::IsWindowVisible;
use windows::Win32::UI::WindowsAndMessaging::SPI_GETCLIENTAREAANIMATION;
use windows::Win32::UI::WindowsAndMessaging::SPI_GETHIGHCONTRAST;
use windows::Win32::UI::WindowsAndMessaging::SPI_GETSCREENREADER;
use windows::Win32::UI::WindowsAndMessaging::SYSTEM_PARAMETERS_INFO_ACTION;
use windows::Win32::UI::WindowsAndMessaging::SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS;
use windows::Win32::UI::WindowsAndMessaging::SystemParametersInfoW;
use windows::core::BOOL;
use windows::core::BSTR;
use windows::core::IUnknown;
use windows::core::PCWSTR;
use windows::core::implement;
use windows::core::w;

use crate::Announcement;
use crate::Settings;
use crate::Urgency;

/// The registry stores the text size as a percentage.
const USUAL_TEXT_SIZE: u32 = 100;

pub(super) fn snapshot() -> Settings {
	Settings {
		screen_reader: screen_reader(),
		reduce_motion: flag(SPI_GETCLIENTAREAANIMATION).map(|animates| !animates),
		bold_text: None,
		increase_contrast: high_contrast(),
		reduce_transparency: setting(
			w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
			w!("EnableTransparency"),
		)
		.map(|enabled| enabled == 0),
		text_scale: Some(text_scale(setting(
			w!(r"Software\Microsoft\Accessibility"),
			w!("TextScaleFactor"),
		))),
	}
}

/// Windows writes the size down once someone has changed it.
fn text_scale(percent: Option<u32>) -> f32 {
	percent
		.filter(|percent| *percent > 0)
		.unwrap_or(USUAL_TEXT_SIZE) as f32
		/ USUAL_TEXT_SIZE as f32
}

/// NVDA and JAWS set the system's flag. Narrator doesn't, and says that it is
/// running in the registry instead.
fn screen_reader() -> Option<bool> {
	let narrator = setting(
		w!(r"Software\Microsoft\Narrator\NoRoam"),
		w!("RunningState"),
	)
	.is_some_and(|running| running != 0);

	if narrator {
		return Some(true);
	}

	flag(SPI_GETSCREENREADER)
}

/// Reads a system parameter that is a yes or a no.
fn flag(parameter: SYSTEM_PARAMETERS_INFO_ACTION) -> Option<bool> {
	let mut value = BOOL::default();
	// SAFETY: Both parameters read this way write one BOOL.
	unsafe {
		SystemParametersInfoW(
			parameter,
			0,
			Some((&raw mut value).cast()),
			SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS::default(),
		)
	}
	.ok()?;
	Some(value.as_bool())
}

fn high_contrast() -> Option<bool> {
	let size = size_of::<HIGHCONTRASTW>() as u32;
	let mut value = HIGHCONTRASTW {
		cbSize: size,
		..HIGHCONTRASTW::default()
	};
	// SAFETY: The structure states its own size and outlives the call.
	unsafe {
		SystemParametersInfoW(
			SPI_GETHIGHCONTRAST,
			size,
			Some((&raw mut value).cast()),
			SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS::default(),
		)
	}
	.ok()?;
	Some(value.dwFlags.contains(HCF_HIGHCONTRASTON))
}

/// Reads a number from the person's own settings.
fn setting(key: PCWSTR, name: PCWSTR) -> Option<u32> {
	let mut value = 0_u32;
	let mut size = size_of::<u32>() as u32;
	// SAFETY: The value and its size are live, and the flag refuses anything
	// but the four bytes they have room for.
	unsafe {
		RegGetValueW(
			HKEY_CURRENT_USER,
			key,
			name,
			RRF_RT_REG_DWORD,
			None,
			Some((&raw mut value).cast()),
			Some(&raw mut size),
		)
	}
	.is_ok()
	.then_some(value)
}

/// Speaks for a window that need not have a provider of its own.
#[implement(IRawElementProviderSimple, Agile = false)]
struct Speaker(HWND);

impl IRawElementProviderSimple_Impl for Speaker_Impl {
	fn ProviderOptions(&self) -> windows::core::Result<ProviderOptions> {
		Ok(ProviderOptions_ServerSideProvider | ProviderOptions_UseComThreading)
	}

	fn GetPatternProvider(&self, _pattern: UIA_PATTERN_ID) -> windows::core::Result<IUnknown> {
		Err(E_NOINTERFACE.into())
	}

	fn GetPropertyValue(&self, _property: UIA_PROPERTY_ID) -> windows::core::Result<VARIANT> {
		// Empty leaves the answer to the window.
		Ok(VARIANT::default())
	}

	fn HostRawElementProvider(&self) -> windows::core::Result<IRawElementProviderSimple> {
		// SAFETY: UI Automation reports a window that is gone as an error.
		unsafe { UiaHostProviderFromHwnd(self.0) }
	}
}

pub(super) fn announce(announcement: &Announcement) -> Result<(), Error> {
	let window = window().ok_or(Error::Unavailable)?;
	let speaker: IRawElementProviderSimple = Speaker(window).into();

	let processing = match announcement.urgency {
		Urgency::Polite => NotificationProcessing_All,
		Urgency::Assertive => NotificationProcessing_ImportantAll,
	};

	let text = BSTR::from(announcement.text.as_str());
	let activity = BSTR::from("leptoskit announcement");

	// SAFETY: The provider and both strings outlive the call.
	unsafe {
		UiaRaiseNotificationEvent(
			&speaker,
			NotificationKind_Other,
			processing,
			&text,
			&activity,
		)
	}
	.map_err(|_| Error::Native)
}

/// The window in front, or any this thread shows while another app is.
fn window() -> Option<HWND> {
	/// Keeps the first window that is shown, and stops there.
	unsafe extern "system" fn first(window: HWND, found: LPARAM) -> BOOL {
		// SAFETY: Windows passes a live window.
		if !unsafe { IsWindowVisible(window) }.as_bool() {
			return true.into();
		}

		// SAFETY: `window` below passes its own live variable, which nothing
		// else touches during the call.
		unsafe { *(found.0 as *mut Option<HWND>) = Some(window) };
		false.into()
	}

	// SAFETY: This only reads the calling thread's state.
	let active = unsafe { GetActiveWindow() };

	if !active.is_invalid() {
		return Some(active);
	}

	let mut found = None;
	// SAFETY: The callback runs before the call returns, and gets this
	// function's own variable.
	let _ = unsafe {
		EnumThreadWindows(
			GetCurrentThreadId(),
			Some(first),
			LPARAM((&raw mut found) as isize),
		)
	};
	found
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn the_text_size_is_a_percentage_and_usual_until_changed() {
		assert_eq!(text_scale(None), 1.0);
		assert_eq!(text_scale(Some(0)), 1.0);
		assert_eq!(text_scale(Some(225)), 2.25);
	}

	#[test]
	fn windows_answers_every_setting_it_has() {
		let settings = snapshot();
		assert!(settings.screen_reader.is_some());
		assert!(settings.reduce_motion.is_some());
		assert!(settings.increase_contrast.is_some());
		assert!(settings.text_scale.is_some());
	}
}
