//! A popover that leaves focus outside, as the list of a combo box does.
#![cfg(target_os = "windows")]
#![allow(unsafe_code, reason = "the mouse is posted through Win32 calls")]

use std::cell::RefCell;
use std::rc::Rc;

use leptoskit_native::Element;
use leptoskit_native::NativeEvent;
use leptoskit_native::NativeKind;
use leptoskit_native::NativeSurface;
use leptoskit_native::components::*;
use leptoskit_windows::WindowsBackend;
use leptoskit_windows::WindowsWindow;
use windows::Win32::Foundation::HWND;
use windows::Win32::Foundation::LPARAM;
use windows::Win32::Foundation::WPARAM;
use windows::Win32::UI::Input::KeyboardAndMouse::GetActiveWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::GetFocus;
use windows::Win32::UI::Input::KeyboardAndMouse::VIRTUAL_KEY;
use windows::Win32::UI::Input::KeyboardAndMouse::VK_ESCAPE;
use windows::Win32::UI::Input::KeyboardAndMouse::VK_TAB;
use windows::Win32::UI::WindowsAndMessaging::IsWindowVisible;
use windows::Win32::UI::WindowsAndMessaging::MA_NOACTIVATE;
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;
use windows::Win32::UI::WindowsAndMessaging::SendMessageW;
use windows::Win32::UI::WindowsAndMessaging::WM_ACTIVATEAPP;
use windows::Win32::UI::WindowsAndMessaging::WM_CHAR;
use windows::Win32::UI::WindowsAndMessaging::WM_KEYDOWN;
use windows::Win32::UI::WindowsAndMessaging::WM_LBUTTONDOWN;
use windows::Win32::UI::WindowsAndMessaging::WM_LBUTTONUP;
use windows::Win32::UI::WindowsAndMessaging::WM_MOUSEACTIVATE;

type Heard = Rc<RefCell<Vec<(NativeKind, NativeEvent)>>>;

struct Shown {
	window: WindowsWindow,
	surface: Rc<RefCell<NativeSurface<WindowsBackend>>>,
	heard: Heard,
}

/// A field, the list that hangs from it, and a button elsewhere.
fn screen(open: bool, initial_focus: &str) -> Element {
	View()
		.child(TextInput().id("city").aria_label("City"))
		.child(
			Popover("city", open)
				.initial_focus(initial_focus)
				.child(Button("Berlin").id("berlin"))
				.child(Button("Bergen")),
		)
		.child(Button("Save").class("mt-40"))
}

fn show(root: &Element) -> Shown {
	let window = WindowsWindow::new("Popover", 480, 320).unwrap();
	let mut backend = WindowsBackend::new().unwrap();
	backend.set_dpi(window.dpi());
	let heard = Heard::default();
	let mut surface = NativeSurface::new(backend);
	let (width, height) = window.client_size().unwrap();
	surface.set_viewport(width, height);
	surface.set_root(root);
	let surface = Rc::new(RefCell::new(surface));
	{
		let (weak, heard) = (Rc::downgrade(&surface), Rc::clone(&heard));
		surface
			.borrow_mut()
			.backend_mut()
			.set_event_listener(Rc::new(move |node, event| {
				let surface = weak.upgrade().unwrap();
				let kind = surface.borrow().kind(node);
				heard.borrow_mut().push((kind, event));
			}));
	}
	window
		.mount(surface.borrow().backend(), surface.borrow().root().unwrap())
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
	/// The control of the widget at `path` from the root.
	fn control(&self, path: &[usize]) -> HWND {
		let surface = self.surface.borrow();
		let mut node = surface.root().unwrap();

		for &index in path {
			node = surface.children(node)[index];
		}

		surface.backend().control(node).unwrap()
	}

	fn list(&self) -> HWND {
		let surface = self.surface.borrow();
		let popover = surface.children(surface.root().unwrap())[1];

		surface.backend().overlay_window(popover).unwrap()
	}

	fn key(&self, window: HWND, key: VIRTUAL_KEY) {
		// SAFETY: The window belongs to this thread.
		unsafe {
			let key = WPARAM(usize::from(key.0));
			PostMessageW(Some(window), WM_KEYDOWN, key, LPARAM(1)).unwrap();
		}
		self.window.pump_messages();
	}

	fn press(&self, window: HWND) {
		// SAFETY: The window belongs to this thread.
		unsafe {
			PostMessageW(Some(window), WM_LBUTTONDOWN, WPARAM(1), LPARAM(0)).unwrap();
			PostMessageW(Some(window), WM_LBUTTONUP, WPARAM(0), LPARAM(0)).unwrap();
		}
		self.window.pump_messages();
	}

	fn dismissals(&self) -> usize {
		let heard = self.heard.borrow();

		heard
			.iter()
			.filter(|(kind, event)| {
				*kind == NativeKind::Popover && matches!(event, NativeEvent::Dismiss)
			})
			.count()
	}
}

/// What has focus, and the window that is active.
fn focus() -> (HWND, HWND) {
	// SAFETY: Both queries only read this thread's state.
	unsafe { (GetFocus(), GetActiveWindow()) }
}

#[test]
fn a_list_leaves_focus_in_its_field() {
	let shown = show(&screen(false, "city"));
	let field = shown.control(&[0]);
	let host = shown.window.handle();
	shown.press(field);
	assert_eq!(focus(), (field, host));
	shown.heard.borrow_mut().clear();

	shown.surface.borrow_mut().set_root(&screen(true, "city"));
	shown.window.pump_messages();
	let list = shown.list();
	// SAFETY: Both windows belong to this thread.
	unsafe {
		assert!(IsWindowVisible(list).as_bool());
		PostMessageW(Some(field), WM_CHAR, WPARAM(usize::from(b'B')), LPARAM(0)).unwrap();
	}
	shown.window.pump_messages();
	assert_eq!(focus(), (field, host));
	assert_eq!(
		*shown.heard.borrow(),
		[(
			NativeKind::TextInput,
			NativeEvent::Change {
				value: "B".to_owned()
			}
		)],
		"the field is typed in, and nothing asks to close the list"
	);

	// A press in the list does not activate its window.
	// SAFETY: The window belongs to this thread.
	let answer = unsafe { SendMessageW(list, WM_MOUSEACTIVATE, None, None) };
	assert_eq!(answer.0, MA_NOACTIVATE as isize);
}

#[test]
fn a_press_elsewhere_asks_the_list_to_close() {
	let shown = show(&screen(true, "city"));
	shown.press(shown.control(&[0]));
	shown.press(shown.control(&[1, 1]));
	assert_eq!(shown.dismissals(), 0, "the field and the list are its own");
	assert!(
		shown
			.heard
			.borrow()
			.iter()
			.any(|(_, event)| matches!(event, NativeEvent::Press)),
		"the option was pressed"
	);

	// SAFETY: The window belongs to this thread.
	unsafe {
		SendMessageW(shown.list(), WM_ACTIVATEAPP, Some(WPARAM(0)), None);
	}
	assert_eq!(shown.dismissals(), 1, "another application is in front");

	shown.press(shown.window.handle());
	assert!(shown.dismissals() > 1);

	// A closed list asks for nothing.
	shown.surface.borrow_mut().set_root(&screen(false, "city"));
	shown.window.pump_messages();
	shown.heard.borrow_mut().clear();
	shown.press(shown.window.handle());
	assert_eq!(shown.dismissals(), 0);
}

#[test]
fn a_popover_that_names_its_own_control_takes_focus() {
	let shown = show(&screen(false, "berlin"));
	shown.press(shown.control(&[0]));
	shown.surface.borrow_mut().set_root(&screen(true, "berlin"));
	shown.window.pump_messages();
	assert_eq!(focus(), (shown.control(&[1, 0]), shown.list()));
}

#[test]
fn a_hint_leaves_the_keyboard_with_its_button() {
	for (popover, what) in [
		(
			(|open| Tooltip("save", "Saves a copy first", open)) as fn(bool) -> Element,
			"a hint",
		),
		(|open| Popover("save", open).child(Text("Saved")), "a note"),
		(
			|open| Tooltip("save", "Saves a copy first", open).child(Button("More")),
			"a hint with a button in it",
		),
	] {
		let screen = |open| {
			View()
				.child(Button("Save").id("save"))
				.child(popover(open))
				.child(Button("Send"))
		};
		let shown = show(&screen(false));
		let (save, send) = (shown.control(&[0]), shown.control(&[2]));
		let host = shown.window.handle();
		shown.press(save);
		shown.surface.borrow_mut().set_root(&screen(true));
		shown.window.pump_messages();

		// SAFETY: The window belongs to this thread.
		assert!(unsafe { IsWindowVisible(shown.list()) }.as_bool(), "{what}");
		assert_eq!(focus(), (save, host), "{what}");

		shown.key(save, VK_ESCAPE);
		assert_eq!(shown.dismissals(), 1, "{what} is asked to close");

		shown.key(save, VK_TAB);
		assert_eq!(focus(), (send, host), "{what}");
	}
}

/// A button, what it opens, and a button after them.
fn opener(overlay: Option<Element>) -> Element {
	View()
		.child(Button("Details").id("details"))
		.children(overlay)
		.child(Button("Send"))
}

#[test]
fn an_overlay_that_closes_gives_the_keyboard_back() {
	let popover = |open| Popover("details", open).child(Button("Copy"));
	let dialog = |open| Modal(open).child(Button("Copy"));

	for (open, closed, what) in [
		(popover(true), Some(popover(false)), "a popover"),
		(popover(true), None, "a popover that is taken away"),
		(dialog(true), Some(dialog(false)), "a dialog"),
		(dialog(true), None, "a dialog that is taken away"),
	] {
		let shown = show(&opener(closed.clone()));
		let details = shown.control(&[0]);
		let host = shown.window.handle();
		shown.press(details);
		shown.surface.borrow_mut().set_root(&opener(Some(open)));
		shown.window.pump_messages();
		let copy = shown.control(&[1, 0]);
		assert_eq!(focus(), (copy, shown.list()), "{what}");

		shown.key(copy, VK_ESCAPE);
		assert!(
			shown
				.heard
				.borrow()
				.iter()
				.any(|(_, event)| matches!(event, NativeEvent::Dismiss)),
			"{what} is asked to close"
		);
		shown.surface.borrow_mut().set_root(&opener(closed));
		shown.window.pump_messages();
		assert_eq!(focus(), (details, host), "{what}");
	}
}
