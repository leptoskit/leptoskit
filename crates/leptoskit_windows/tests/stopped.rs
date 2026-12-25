//! An application that stopped says why, also after its window closed.
#![cfg(target_os = "windows")]
#![allow(unsafe_code, reason = "the test finds and closes a message box")]

use std::time::Duration;
use std::time::Instant;

use leptoskit_windows::WindowsWindow;
use windows::Win32::Foundation::LPARAM;
use windows::Win32::Foundation::WPARAM;
use windows::Win32::UI::WindowsAndMessaging::FindWindowExW;
use windows::Win32::UI::WindowsAndMessaging::FindWindowW;
use windows::Win32::UI::WindowsAndMessaging::GetWindowTextW;
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;
use windows::Win32::UI::WindowsAndMessaging::WM_CLOSE;
use windows::core::PCWSTR;
use windows::core::w;

/// Waits for the message box, closes it, and returns what it said.
fn read_and_close() -> Option<String> {
	let started = Instant::now();

	while started.elapsed() < Duration::from_secs(20) {
		// SAFETY: The class and title are literals, and a handle that is gone
		// by the next call only makes that call fail.
		let text = unsafe {
			FindWindowW(w!("#32770"), w!("Stopped App"))
				.ok()
				.and_then(|dialog| {
					let mut after = None;
					let mut said = String::new();

					// The box holds its picture and its words in windows of one class.
					while let Ok(label) =
						FindWindowExW(Some(dialog), after, w!("Static"), PCWSTR::null())
					{
						let mut text = [0; 256];
						let length = GetWindowTextW(label, &mut text);
						said.push_str(&String::from_utf16_lossy(
							&text[..usize::try_from(length).unwrap_or(0)],
						));
						after = Some(label);
					}

					// The words come a moment after the box.
					(!said.is_empty()).then(|| {
						PostMessageW(Some(dialog), WM_CLOSE, WPARAM(0), LPARAM(0)).unwrap();
						said
					})
				})
		};

		if text.is_some() {
			return text;
		}

		std::thread::sleep(Duration::from_millis(20));
	}

	None
}

#[test]
fn a_stopped_application_says_why_after_its_window_closed() {
	let window = WindowsWindow::new("Stopped App Window", 200, 100).unwrap();
	window.close().unwrap();

	let reader = std::thread::spawn(read_and_close);
	leptoskit_windows::show_stopped("Stopped App", "The list ran out of memory.");

	assert_eq!(
		reader.join().unwrap().as_deref(),
		Some("The list ran out of memory.")
	);
}
