//! Which scroll bars a page has.
#![cfg(target_os = "windows")]
#![allow(unsafe_code, reason = "a window's bars are read through Win32 calls")]

use leptoskit_native::NativeSurface;
use leptoskit_native::components::*;
use leptoskit_windows::WindowsBackend;
use leptoskit_windows::WindowsWindow;
use windows::Win32::UI::WindowsAndMessaging::GWL_STYLE;
use windows::Win32::UI::WindowsAndMessaging::GetParent;
use windows::Win32::UI::WindowsAndMessaging::GetWindowLongW;
use windows::Win32::UI::WindowsAndMessaging::WS_HSCROLL;
use windows::Win32::UI::WindowsAndMessaging::WS_VSCROLL;

/// Whether a page with content of this class has a bar below and beside it.
fn bars(content: &str) -> [bool; 2] {
	let window = WindowsWindow::new("Scroll", 480, 480).unwrap();
	let mut backend = WindowsBackend::new().unwrap();
	backend.set_dpi(window.dpi());
	let mut surface = NativeSurface::new(backend);
	let (width, height) = window.client_size().unwrap();
	surface.set_viewport(width, height);
	surface.set_root(
		&ScrollView()
			.class("w-full h-full p-4")
			.child(View().class(content)),
	);
	let page = surface.root().unwrap();
	window.mount(surface.backend(), page).unwrap();
	window.show();
	window.pump_messages();

	// SAFETY: The page and its document belong to this thread.
	let style = unsafe {
		let document = surface.backend().scroll_document(page).unwrap();
		GetWindowLongW(GetParent(document).unwrap(), GWL_STYLE) as u32
	};

	[WS_HSCROLL, WS_VSCROLL].map(|bar| style & bar.0 != 0)
}

#[test]
fn a_long_page_has_no_bar_below_it() {
	assert_eq!(bars("w-full h-[200px] shrink-0"), [false, false]);
	assert_eq!(bars("w-full h-[2000px] shrink-0"), [false, true]);
	assert_eq!(bars("w-[2000px] h-[2000px] shrink-0"), [true, true]);
}
