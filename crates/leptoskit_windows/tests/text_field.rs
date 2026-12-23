//! Who a text field's text belongs to: the app when it gives one, and the
//! person typing when it doesn't.
#![cfg(target_os = "windows")]
#![allow(unsafe_code, reason = "the field is typed into through Win32 calls")]

use std::cell::RefCell;
use std::rc::Rc;

use leptoskit_native::Element;
use leptoskit_native::NativeEvent;
use leptoskit_native::NativeSurface;
use leptoskit_native::components::*;
use leptoskit_windows::WindowsBackend;
use leptoskit_windows::WindowsWindow;
use windows::Win32::Foundation::HWND;
use windows::Win32::Foundation::LPARAM;
use windows::Win32::Foundation::WPARAM;
use windows::Win32::UI::Controls::EM_GETSEL;
use windows::Win32::UI::Controls::EM_SETSEL;
use windows::Win32::UI::Input::KeyboardAndMouse::SetFocus;
use windows::Win32::UI::WindowsAndMessaging::EnumChildWindows;
use windows::Win32::UI::WindowsAndMessaging::GetClassNameW;
use windows::Win32::UI::WindowsAndMessaging::GetWindowTextW;
use windows::Win32::UI::WindowsAndMessaging::SendMessageW;
use windows::Win32::UI::WindowsAndMessaging::WM_CHAR;
use windows::core::BOOL;

struct Shown {
	window: WindowsWindow,
	surface: NativeSurface<WindowsBackend>,
	/// The text of the last change the field reported.
	heard: Rc<RefCell<String>>,
}

fn show(root: &Element) -> Shown {
	let window = WindowsWindow::new("Text field", 480, 320).unwrap();
	let mut backend = WindowsBackend::new().unwrap();
	backend.set_dpi(window.dpi());
	let mut surface = NativeSurface::new(backend);
	let heard = Rc::new(RefCell::new(String::new()));
	let listener = Rc::clone(&heard);
	surface
		.backend_mut()
		.set_event_listener(Rc::new(move |_, event| {
			if let NativeEvent::Change { value } = event {
				*listener.borrow_mut() = value;
			}
		}));
	let (width, height) = window.client_size().unwrap();
	surface.set_viewport(width, height);
	surface.set_root(root);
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
	fn update(&mut self, root: &Element) {
		self.surface.set_root(root);
		self.window.pump_messages();
	}

	/// The window's only edit control.
	fn field(&self) -> HWND {
		unsafe extern "system" fn visit(window: HWND, found: LPARAM) -> BOOL {
			let mut class = [0_u16; 32];
			// SAFETY: The window is alive, and the buffer states its length.
			let length = unsafe { GetClassNameW(window, &mut class) };
			let class = String::from_utf16_lossy(&class[..usize::try_from(length).unwrap()]);

			if !class.eq_ignore_ascii_case("Edit") {
				return true.into();
			}

			// SAFETY: `field` passes a live `HWND` for the length of the call.
			unsafe { *(found.0 as *mut HWND) = window };
			false.into()
		}

		let mut found = HWND::default();
		// SAFETY: `found` outlives the enumeration, which ends early on a match.
		let _ = unsafe {
			EnumChildWindows(
				Some(self.window.handle()),
				Some(visit),
				LPARAM((&raw mut found) as isize),
			)
		};
		assert!(!found.is_invalid(), "the window has a field");
		found
	}

	fn text(&self) -> String {
		let mut text = [0_u16; 64];
		// SAFETY: The window is alive, and the buffer states its own length.
		let length = unsafe { GetWindowTextW(self.field(), &mut text) };
		String::from_utf16_lossy(&text[..usize::try_from(length).unwrap()])
	}

	fn type_text(&self, text: &str) {
		for unit in text.encode_utf16() {
			// SAFETY: The field belongs to this thread.
			unsafe {
				SendMessageW(
					self.field(),
					WM_CHAR,
					Some(WPARAM(usize::from(unit))),
					Some(LPARAM(1)),
				)
			};
		}

		self.window.pump_messages();
	}
}

#[test]
fn a_field_without_a_text_keeps_what_the_person_typed() {
	for (build, theirs, typed) in [
		(TextInput as fn() -> Element, "Ada", "hi"),
		(PasswordInput, "Ada", "hi"),
		(TextArea, "Ada", "hi"),
		(NumberInput, "12", "34"),
	] {
		let field = |hint: &str| {
			View().class("p-4").child(
				build()
					.accessibility_label("Name")
					.placeholder(hint)
					.class("w-40 h-20"),
			)
		};
		let mut shown = show(&field("Name"));

		shown.type_text(typed);
		assert_eq!(shown.heard.borrow().as_str(), typed);
		assert_eq!(shown.text(), typed);

		shown.update(&field("Your name"));
		assert_eq!(shown.text(), typed);

		// The app's own text replaces it, and taking that away empties the
		// field.
		let controlled = View().class("p-4").child(
			build()
				.accessibility_label("Name")
				.value(theirs)
				.class("w-40 h-20"),
		);
		shown.update(&controlled);
		assert_eq!(shown.text(), theirs);

		shown.type_text("5");
		assert_eq!(shown.text(), theirs, "the app gave the text and kept it");

		shown.update(&field("Name"));
		assert_eq!(shown.text(), "");
	}
}

#[test]
fn a_field_keeps_its_caret_when_the_app_rewrites_the_text() {
	for build in [TextInput as fn() -> Element, TextArea] {
		let field = |value: &str| {
			View().class("p-4").child(
				build()
					.accessibility_label("Amount")
					.value(value)
					.class("w-40 h-20"),
			)
		};
		let mut shown = show(&field("1234"));
		let edit = shown.field();
		// SAFETY: The field belongs to this thread.
		let select = |start: usize, end: isize| unsafe {
			SendMessageW(edit, EM_SETSEL, Some(WPARAM(start)), Some(LPARAM(end)))
		};
		let selected = || {
			// SAFETY: The field belongs to this thread. Without places to
			// write to, it answers both ends in one number.
			let ends = unsafe { SendMessageW(edit, EM_GETSEL, None, None) }.0;
			(ends & 0xffff, ends >> 16)
		};

		// Nobody is typing in it yet.
		select(1, 2);
		shown.update(&field("12345"));
		assert_eq!(selected(), (1, 2));

		// SAFETY: The field belongs to this thread.
		unsafe { SetFocus(Some(edit)) }.unwrap();
		select(2, 2);
		shown.update(&field("12,345"));
		assert_eq!(selected(), (3, 3));

		select(6, 6);
		shown.update(&field("Bookings"));
		assert_eq!(selected(), (8, 8));
	}
}
