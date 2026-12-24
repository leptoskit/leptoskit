//! A checkbox shows whether it is on, off, or half ticked.
#![cfg(target_os = "windows")]
#![allow(unsafe_code, reason = "the control is found through Win32 calls")]

use std::cell::RefCell;
use std::rc::Rc;

use leptoskit_native::NativeEvent;
use leptoskit_native::NativeSurface;
use leptoskit_native::components::*;
use leptoskit_windows::WindowsBackend;
use leptoskit_windows::WindowsWindow;
use windows::Win32::Foundation::HWND;
use windows::Win32::Foundation::LPARAM;
use windows::Win32::UI::Controls::BST_CHECKED;
use windows::Win32::UI::Controls::BST_INDETERMINATE;
use windows::Win32::UI::Controls::BST_UNCHECKED;
use windows::Win32::UI::WindowsAndMessaging::BM_CLICK;
use windows::Win32::UI::WindowsAndMessaging::BM_GETCHECK;
use windows::Win32::UI::WindowsAndMessaging::EnumChildWindows;
use windows::Win32::UI::WindowsAndMessaging::GetClassNameW;
use windows::Win32::UI::WindowsAndMessaging::SendMessageW;
use windows::core::BOOL;

/// The window's only button.
fn button(window: &WindowsWindow) -> HWND {
	unsafe extern "system" fn visit(window: HWND, found: LPARAM) -> BOOL {
		let mut class = [0_u16; 32];
		// SAFETY: The window is alive, and the buffer states its length.
		let length = unsafe { GetClassNameW(window, &mut class) };
		let class = String::from_utf16_lossy(&class[..usize::try_from(length).unwrap()]);

		if class.eq_ignore_ascii_case("BUTTON") {
			// SAFETY: `button` passes a live slot for the length of the call.
			unsafe { *(found.0 as *mut Option<HWND>) = Some(window) };
		}

		true.into()
	}

	let mut found = None::<HWND>;
	// SAFETY: `found` outlives the enumeration.
	let _ = unsafe {
		EnumChildWindows(
			Some(window.handle()),
			Some(visit),
			LPARAM(&raw mut found as isize),
		)
	};
	found.expect("a checkbox")
}

#[test]
fn a_checkbox_can_be_half_ticked() {
	let tree = |checked: bool, mixed: bool| {
		View().child(
			Checkbox(checked)
				.indeterminate(mixed)
				.aria_label("All mailboxes"),
		)
	};

	let window = WindowsWindow::new("Checkbox", 320, 200).unwrap();
	let mut backend = WindowsBackend::new().unwrap();
	backend.set_dpi(window.dpi());
	let mut surface = NativeSurface::new(backend);
	let proposed = Rc::new(RefCell::new(Vec::new()));
	let listener = Rc::clone(&proposed);
	surface
		.backend_mut()
		.set_event_listener(Rc::new(move |_, event| {
			if let NativeEvent::Toggle { checked } = event {
				listener.borrow_mut().push(checked);
			}
		}));
	let (width, height) = window.client_size().unwrap();
	surface.set_viewport(width, height);
	surface.set_root(&tree(false, true));
	window
		.mount(surface.backend(), surface.root().unwrap())
		.unwrap();
	window.show();
	window.pump_messages();
	let control = button(&window);
	// SAFETY: The control lives as long as `surface`.
	let state = || unsafe { SendMessageW(control, BM_GETCHECK, None, None).0 };

	for (checked, mixed, shown) in [
		(false, true, BST_INDETERMINATE),
		(true, true, BST_INDETERMINATE),
		(true, false, BST_CHECKED),
		(false, false, BST_UNCHECKED),
	] {
		surface.set_root(&tree(checked, mixed));
		assert_eq!(state(), isize::try_from(shown.0).unwrap());
		proposed.borrow_mut().clear();
		// SAFETY: As above.
		unsafe { SendMessageW(control, BM_CLICK, None, None) };
		window.pump_messages();
		assert_eq!(*proposed.borrow(), [!checked], "{checked} {mixed}");
		assert_eq!(
			state(),
			isize::try_from(shown.0).unwrap(),
			"the app has not taken it yet"
		);
	}
}
