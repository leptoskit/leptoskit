//! A window hears of changed Windows settings, and reads the text size.
#![cfg(target_os = "windows")]
#![allow(unsafe_code, reason = "the test sends a Win32 message")]

use std::time::Duration;
use std::time::Instant;

use leptoskit_windows::WindowsWindow;
use windows::Win32::Foundation::LPARAM;
use windows::Win32::Foundation::WPARAM;
use windows::Win32::UI::WindowsAndMessaging::SendMessageW;
use windows::Win32::UI::WindowsAndMessaging::WM_SETTINGCHANGE;

#[test]
fn a_changed_setting_is_told_once_and_ends_the_wait() {
	let window = WindowsWindow::new("Settings", 200, 100).unwrap();
	window.pump_messages();
	window.take_settings_change();
	assert!(!window.take_settings_change());

	// SAFETY: The window is live, and this message carries nothing.
	unsafe {
		SendMessageW(
			window.handle(),
			WM_SETTINGCHANGE,
			Some(WPARAM(0)),
			Some(LPARAM(0)),
		);
	}

	let started = Instant::now();
	window
		.wait_for_messages(Some(Duration::from_secs(20)))
		.unwrap();
	assert!(
		started.elapsed() < Duration::from_secs(10),
		"the change ends the wait"
	);
	assert!(window.take_settings_change());
	assert!(!window.take_settings_change());
}

#[test]
fn the_text_size_is_one_the_settings_offer() {
	let factor = WindowsWindow::text_scale().factor();
	assert!((1.0..=2.25).contains(&factor), "{factor}");
}
