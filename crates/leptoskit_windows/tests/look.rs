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
fn look() {
	let one = |class: &str, value: &str| {
		Select()
			.accessibility_label("Country")
			.class(class)
			.placeholder("Pick a country")
			.value(value)
			.option_item(SelectOption::new("no", "Norway").group("Europe"))
			.option_item(SelectOption::new("dk", "Denmark").group("Europe"))
			.option_item(SelectOption::new("ar", "العربية").group("Africa"))
			.option_item(SelectOption::new("ng", "Nigeria").group("Africa"))
			.option_item(
				SelectOption::new("aq", "Antarctica")
					.group("Africa")
					.disabled(true),
			)
	};
	let rtl = std::env::var("RTL").is_ok();
	let which = std::env::var("WHICH").unwrap_or_default();
	let page = View()
		.class("p-4 gap-3 bg-white")
		.direction(if rtl {
			leptoskit_yoga::Direction::Rtl
		} else {
			leptoskit_yoga::Direction::Ltr
		})
		.child(one(
			if which == "b" {
				"w-60 h-8"
			} else {
				"w-60 h-12 border border-slate-500 rounded-lg px-3"
			},
			"no",
		))
		.child(ColorPicker().accessibility_label("Ink").value("#2563eb"))
		.child(one("w-60 h-12 border border-slate-500 px-3 text-lg", ""))
		.child(one("w-60 h-12 bg-slate-800 text-white px-3", "ng").enabled(which != "c"))
		.child(one("w-60", ""));
	let shown = show(&page);
	unsafe {
		SetWindowPos(
			shown.window.handle(),
			Some(HWND_TOPMOST),
			10,
			10,
			0,
			0,
			SWP_NOSIZE,
		)
		.unwrap();
	}
	unsafe {
		SetFocus(Some(shown.list())).unwrap();
		if which != "c" {
			SendMessageW(shown.list(), CB_SHOWDROPDOWN, Some(WPARAM(1)), None);
		}
	}
	if let Ok(shot) = std::env::var("SHOT") {
		let script = format!(
			"Start-Sleep 2; Add-Type -AssemblyName System.Drawing,System.Windows.Forms; $b=[System.Windows.Forms.Screen]::PrimaryScreen.Bounds; $i=New-Object System.Drawing.Bitmap 700,500; $g=[System.Drawing.Graphics]::FromImage($i); $g.CopyFromScreen(0,0,0,0,$i.Size); $i.Save('{shot}')"
		);
		let mut child = std::process::Command::new("powershell")
			.args(["-NoProfile", "-Command", &script])
			.spawn()
			.unwrap();
		while child.try_wait().unwrap().is_none() {
			shown.window.pump_messages();
			std::thread::sleep(std::time::Duration::from_millis(20));
		}
		return;
	}
	for _ in 0..60 {
		shown.window.pump_messages();
		std::thread::sleep(std::time::Duration::from_millis(50));
	}
}
