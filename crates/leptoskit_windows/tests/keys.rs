//! Keys reach the application at the element with focus, before the control
//! acts on them.
#![cfg(target_os = "windows")]
#![allow(unsafe_code, reason = "keys are posted through Win32 calls")]

use std::cell::RefCell;
use std::rc::Rc;

use leptoskit_native::Element;
use leptoskit_native::EventOutcome;
use leptoskit_native::KeyPress;
use leptoskit_native::NativeEvent;
use leptoskit_native::NativeKind;
use leptoskit_native::NativeSurface;
use leptoskit_native::components::*;
use leptoskit_windows::WindowsBackend;
use leptoskit_windows::WindowsWindow;
use windows::Win32::Foundation::HWND;
use windows::Win32::Foundation::LPARAM;
use windows::Win32::Foundation::WPARAM;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::GetWindowTextW;
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;
use windows::Win32::UI::WindowsAndMessaging::WM_KEYDOWN;

struct Shown {
	window: WindowsWindow,
	surface: Rc<NativeSurface<WindowsBackend>>,
	heard: Rc<RefCell<Vec<(NativeKind, KeyPress)>>>,
}

fn show(root: &Element) -> Shown {
	let window = WindowsWindow::new("Keys", 480, 320).unwrap();
	let mut backend = WindowsBackend::new().unwrap();
	backend.set_dpi(window.dpi());
	let mut surface = NativeSurface::new(backend);
	let (width, height) = window.client_size().unwrap();
	surface.set_viewport(width, height);
	surface.set_root(root);
	let heard = Rc::new(RefCell::new(Vec::new()));
	let surface = Rc::new_cyclic(|weak: &std::rc::Weak<NativeSurface<WindowsBackend>>| {
		let (weak, heard) = (weak.clone(), Rc::clone(&heard));
		surface
			.backend_mut()
			.set_key_listener(Rc::new(move |node, key| {
				let surface = weak.upgrade().unwrap();
				heard.borrow_mut().push((surface.kind(node), key.clone()));
				surface.dispatch_event(node, &NativeEvent::Key(key.clone()))
			}));
		surface
	});
	window
		.mount(surface.backend(), surface.root().unwrap())
		.unwrap();
	window.show();
	window.pump_messages();
	Shown {
		window,
		surface,
		heard,
	}
}

impl Shown {
	fn control(&self, kind: NativeKind) -> HWND {
		let root = self.surface.root().unwrap();
		let node = self
			.surface
			.children(root)
			.iter()
			.copied()
			.find(|child| self.surface.kind(*child) == kind)
			.unwrap();
		self.surface.backend().control(node).unwrap()
	}

	/// Presses a key in `window` with `held` down.
	fn press(&self, window: HWND, key: VIRTUAL_KEY, held: &[VIRTUAL_KEY]) {
		let mut keyboard = [0_u8; 256];

		for key in held {
			keyboard[usize::from(key.0)] = 0x80;
		}

		// SAFETY: The window belongs to this thread, and so does the state of
		// the keyboard its messages are read with.
		unsafe {
			let scan = MapVirtualKeyW(u32::from(key.0), MAPVK_VK_TO_VSC) as isize;
			SetKeyboardState(&keyboard).unwrap();
			PostMessageW(
				Some(window),
				WM_KEYDOWN,
				WPARAM(usize::from(key.0)),
				LPARAM(1 | scan << 16),
			)
			.unwrap();
			self.window.pump_messages();
			SetKeyboardState(&[0; 256]).unwrap();
		}
	}
}

fn text(window: HWND) -> String {
	let mut text = [0_u16; 32];
	// SAFETY: The window is alive, and the buffer states its own length.
	let length = unsafe { GetWindowTextW(window, &mut text) };
	String::from_utf16_lossy(&text[..usize::try_from(length).unwrap()])
}

#[test]
fn a_key_reaches_the_app_and_then_the_control() {
	let shown = show(
		&View()
			.child(TextInput().aria_label("Name").on_key(|key| {
				if key.key == "b" {
					EventOutcome::Handled
				} else {
					EventOutcome::Unhandled
				}
			}))
			.child(Button("Save")),
	);
	let field = shown.control(NativeKind::TextInput);
	shown.press(field, VK_A, &[]);
	shown.press(field, VK_B, &[]);
	shown.press(field, VK_C, &[VK_SHIFT]);
	shown.press(field, VK_SHIFT, &[VK_SHIFT]);
	assert_eq!(text(field), "aC", "the app took the b");

	let button = shown.control(NativeKind::Button);
	shown.press(button, VK_RIGHT, &[]);
	shown.press(button, VK_F5, &[]);
	shown.press(shown.window.handle(), VK_K, &[VK_CONTROL]);

	assert_eq!(
		*shown.heard.borrow(),
		[
			(NativeKind::TextInput, KeyPress::new("a")),
			(NativeKind::TextInput, KeyPress::new("b")),
			(NativeKind::TextInput, KeyPress::new("C").shift()),
			(NativeKind::Button, KeyPress::new("ArrowRight")),
			(NativeKind::Button, KeyPress::new("F5")),
			(NativeKind::View, KeyPress::new("k").ctrl()),
		]
	);
}

#[test]
fn a_key_in_a_popover_reaches_the_app() {
	let shown = show(
		&View()
			.child(Button("Account").id("account"))
			.child(Popover("account", true).child(Button("Sign out"))),
	);
	let root = shown.surface.root().unwrap();
	let popover = shown.surface.children(root)[1];
	let item = shown.surface.children(popover)[0];
	let backend = shown.surface.backend();
	assert_eq!(backend.overlay_shown(popover), Some(true));

	shown.press(backend.control(item).unwrap(), VK_DOWN, &[]);
	// With focus on nothing, the popover itself is asked.
	shown.press(backend.overlay_window(popover).unwrap(), VK_HOME, &[]);

	assert_eq!(
		*shown.heard.borrow(),
		[
			(NativeKind::Button, KeyPress::new("ArrowDown")),
			(NativeKind::Popover, KeyPress::new("Home")),
		]
	);
}

#[test]
fn a_text_area_lets_go_of_the_keyboard() {
	let shown = show(
		&View()
			.child(TextInput().aria_label("Name"))
			.child(TextArea().aria_label("Notes"))
			.child(Button("Save")),
	);
	let name = shown.control(NativeKind::TextInput);
	let notes = shown.control(NativeKind::TextArea);
	let save = shown.control(NativeKind::Button);
	// SAFETY: All of these windows belong to this thread.
	let focus = || unsafe { GetFocus() };

	// SAFETY: As above.
	unsafe { SetFocus(Some(notes)) }.unwrap();
	shown.press(notes, VK_TAB, &[]);
	assert_eq!(focus(), save, "Tab goes on to the button");

	shown.press(save, VK_TAB, &[VK_SHIFT]);
	assert_eq!(focus(), notes);
	shown.press(notes, VK_TAB, &[VK_SHIFT]);
	assert_eq!(focus(), name, "Shift and Tab go back to the field");

	shown.press(name, VK_TAB, &[]);
	shown.press(notes, VK_ESCAPE, &[]);
	assert_eq!(focus(), notes, "Escape leaves the text area where it is");
	shown.press(notes, VK_RETURN, &[]);
	shown.press(notes, VK_A, &[]);
	assert_eq!(text(notes), "\r\na", "Enter starts a new line");
}
