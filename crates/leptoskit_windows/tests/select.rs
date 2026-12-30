//! A `Select` and a `ColorPicker` show the app's value, and tell the app only
//! what a person chooses.
#![cfg(target_os = "windows")]
#![allow(
	unsafe_code,
	reason = "the list is opened and read through Win32 calls"
)]

use std::cell::RefCell;
use std::rc::Rc;

use leptoskit_native::Element;
use leptoskit_native::EventOutcome;
use leptoskit_native::NativeEvent;
use leptoskit_native::NativeSurface;
use leptoskit_native::SelectOption;
use leptoskit_native::components::*;
use leptoskit_windows::WindowsBackend;
use leptoskit_windows::WindowsWindow;
use windows::Win32::Foundation::HWND;
use windows::Win32::Foundation::LPARAM;
use windows::Win32::Foundation::RECT;
use windows::Win32::Foundation::WPARAM;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::BOOL;

struct Shown {
	window: WindowsWindow,
	surface: NativeSurface<WindowsBackend>,
	/// Everything the list told the app.
	heard: Rc<RefCell<Vec<String>>>,
}

fn country(value: &str, hint: &str) -> Element {
	View().class("p-4").child(
		Select()
			.accessibility_label("Country")
			.aria_description(hint)
			.class("w-60 h-12 border border-slate-500 px-3")
			.placeholder("Pick a country")
			.value(value)
			.option_item(SelectOption::new("no", "Norway").group("Europe"))
			.option_item(SelectOption::new("dk", "Denmark").group("Europe"))
			.option_item(SelectOption::new("ng", "Nigeria").group("Africa"))
			.option_item(
				SelectOption::new("aq", "Antarctica")
					.group("Africa")
					.disabled(true),
			),
	)
}

fn show(root: &Element) -> Shown {
	let window = WindowsWindow::new("Select", 480, 320).unwrap();
	let mut backend = WindowsBackend::new().unwrap();
	backend.set_dpi(window.dpi());
	let mut surface = NativeSurface::new(backend);
	let heard = Rc::new(RefCell::new(Vec::new()));
	let listener = Rc::clone(&heard);
	surface
		.backend_mut()
		.set_event_listener(Rc::new(move |_, event| {
			if let NativeEvent::Change { value } = event {
				listener.borrow_mut().push(value);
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

	/// The window's only combo box.
	fn list(&self) -> HWND {
		self.control("ComboBox")
	}

	/// The window's only control of the class `name`.
	fn control(&self, name: &str) -> HWND {
		unsafe extern "system" fn visit(window: HWND, found: LPARAM) -> BOOL {
			let mut class = [0_u16; 32];
			// SAFETY: The window is alive, and the buffer states its length.
			let length = unsafe { GetClassNameW(window, &mut class) };
			let class = String::from_utf16_lossy(&class[..usize::try_from(length).unwrap()]);

			// SAFETY: `control` passes both for the length of the call.
			let (name, found) = unsafe { &mut *(found.0 as *mut (&str, HWND)) };

			if class.eq_ignore_ascii_case(name) {
				*found = window;
			}

			found.is_invalid().into()
		}

		let mut found = (name, HWND::default());
		// SAFETY: `found` outlives the enumeration, which ends early on a match.
		let _ = unsafe {
			EnumChildWindows(
				Some(self.window.handle()),
				Some(visit),
				LPARAM((&raw mut found) as isize),
			)
		};
		assert!(!found.1.is_invalid(), "the window has a {name}");
		found.1
	}

	fn ask(&self, message: u32, number: usize) -> isize {
		// SAFETY: The list belongs to this thread, and none of the messages
		// here carry memory.
		let answer =
			unsafe { SendMessageW(self.list(), message, Some(WPARAM(number)), Some(LPARAM(0))) };
		self.window.pump_messages();
		answer.0
	}

	/// The words on the closed list, which a screen reader says as its value.
	fn text(&self) -> String {
		let mut text = [0_u16; 64];
		// SAFETY: The window is alive, and the buffer states its own length.
		let length = unsafe { GetWindowTextW(self.list(), &mut text) };
		String::from_utf16_lossy(&text[..usize::try_from(length).unwrap()])
	}

	fn press(&self, key: VIRTUAL_KEY) {
		// SAFETY: The list belongs to this thread.
		unsafe {
			SetFocus(Some(self.list())).unwrap();
			PostMessageW(
				Some(self.list()),
				WM_KEYDOWN,
				WPARAM(usize::from(key.0)),
				LPARAM(1),
			)
			.unwrap();
		}
		self.window.pump_messages();
	}

	fn is_open(&self) -> bool {
		self.ask(CB_GETDROPPEDSTATE, 0) != 0
	}

	fn heard(&self) -> Vec<String> {
		self.heard.take()
	}
}

#[test]
fn the_app_hears_what_a_person_chooses_and_keeps_its_own_value() {
	let mut shown = show(&country("", ""));
	assert_eq!(shown.ask(CB_GETCOUNT, 0), 7, "with a placeholder");
	assert_eq!(shown.text(), "Pick a country");
	assert_eq!(shown.heard(), [""; 0], "showing it chooses nothing");

	// The heading above Norway is passed over.
	shown.press(VK_DOWN);
	assert_eq!(shown.heard(), ["no"]);
	assert_eq!(shown.text(), "Pick a country", "the app has not taken it");

	shown.update(&country("no", ""));
	assert_eq!(shown.text(), "Norway");
	assert_eq!(shown.ask(CB_GETCOUNT, 0), 6, "without a placeholder");
	assert_eq!(shown.heard(), [""; 0], "the app's own value is no choice");

	shown.update(&country("dk", ""));
	shown.press(VK_DOWN);
	assert_eq!(shown.heard(), ["ng"], "over the heading of the next group");

	shown.update(&country("ng", ""));
	shown.press(VK_DOWN);
	assert_eq!(shown.heard(), [""; 0], "Antarctica is off");
	assert_eq!(shown.text(), "Nigeria");
}

#[test]
fn an_open_list_waits_for_the_choice() {
	let mut shown = show(&country("no", ""));
	shown.ask(CB_SHOWDROPDOWN, 1);
	assert!(shown.is_open());

	shown.press(VK_DOWN);
	shown.press(VK_DOWN);
	assert_eq!(shown.heard(), [""; 0], "looking is not choosing");

	// The app draws the list again while a person is in it.
	shown.update(&country("no", "Where you live"));
	assert!(shown.is_open());

	shown.press(VK_RETURN);
	assert!(!shown.is_open());
	assert_eq!(shown.heard(), ["ng"]);
	assert_eq!(shown.text(), "Norway", "the app has not taken it");

	// Escape closes the list, and only the next one is for what is around it.
	let keys = Rc::new(RefCell::new(Vec::new()));
	let listener = Rc::clone(&keys);
	shown
		.surface
		.backend_mut()
		.set_key_listener(Rc::new(move |_, key| {
			listener.borrow_mut().push(key.key.clone());
			EventOutcome::Unhandled
		}));
	shown.ask(CB_SHOWDROPDOWN, 1);
	shown.press(VK_DOWN);
	shown.press(VK_ESCAPE);
	assert!(!shown.is_open());
	assert_eq!(*keys.borrow(), [""; 0]);
	shown.press(VK_ESCAPE);
	assert_eq!(*keys.borrow(), ["Escape"]);
	assert_eq!(shown.heard(), [""; 0], "Escape chooses nothing");
	assert_eq!(shown.text(), "Norway");
}

#[test]
fn the_closed_list_fills_its_place() {
	let shown = show(&country("no", ""));
	let mut bounds = RECT::default();
	// SAFETY: The window is alive, and the buffer outlives the call.
	unsafe { GetWindowRect(shown.list(), &raw mut bounds) }.unwrap();
	let scale = shown.window.dpi() as f32 / 96.0;
	// `w-60 h-12`, inside a border of one point.
	let place = [238.0, 46.0].map(|length: f32| (length * scale).round() as i32);

	assert_eq!(
		[bounds.right - bounds.left, bounds.bottom - bounds.top],
		place
	);
}

#[test]
fn a_color_picker_tells_the_app_the_color_a_person_picks() {
	const PICKED: usize = 1;

	/// Asks for more red in the color dialog, and closes it with OK.
	unsafe extern "system" fn pick(window: HWND, _: u32, timer: usize, _: u32) {
		const RED: i32 = 0x2c2;
		// SAFETY: The timer runs on the thread of the dialog, whose controls
		// have numbers that Windows documents.
		unsafe {
			let dialog = GetLastActivePopup(window);

			if dialog == window {
				return;
			}

			KillTimer(Some(window), timer).unwrap();
			SetDlgItemInt(dialog, RED, 255, false).unwrap();
			let ok = WPARAM(usize::try_from(IDOK.0).unwrap());
			PostMessageW(Some(dialog), WM_COMMAND, ok, LPARAM(0)).unwrap();
		}
	}

	let shown = show(
		&View()
			.class("p-4")
			.child(ColorPicker().accessibility_label("Ink").value("#2563eb")),
	);
	let press = || {
		let button = shown.control("Button");
		// SAFETY: The button and the timer belong to this thread.
		unsafe {
			SetTimer(Some(shown.window.handle()), PICKED, 50, Some(pick));
			SendMessageW(button, BM_CLICK, None, None);
		}
		shown.window.pump_messages();
	};

	press();
	assert_eq!(shown.heard(), ["#ff63eb"]);
	// The app has not taken it, so the dialog opens on the app's color again.
	press();
	assert_eq!(shown.heard(), ["#ff63eb"]);
}
