//! Which window is in front, which decides where Tab goes next, what a
//! screen reader reads next, and what a click reaches.
#![cfg(target_os = "windows")]
#![allow(unsafe_code, reason = "windows are found through Win32 calls")]

use leptoskit_native::Element;
use leptoskit_native::NativeSurface;
use leptoskit_native::components::*;
use leptoskit_windows::WindowsBackend;
use leptoskit_windows::WindowsWindow;
use windows::Win32::Foundation::HWND;
use windows::Win32::Foundation::POINT;
use windows::Win32::Graphics::Gdi::DCX_CACHE;
use windows::Win32::Graphics::Gdi::GetDCEx;
use windows::Win32::Graphics::Gdi::GetPixel;
use windows::Win32::Graphics::Gdi::RDW_INVALIDATE;
use windows::Win32::Graphics::Gdi::RDW_UPDATENOW;
use windows::Win32::Graphics::Gdi::RedrawWindow;
use windows::Win32::Graphics::Gdi::ReleaseDC;
use windows::Win32::UI::WindowsAndMessaging::CWP_SKIPINVISIBLE;
use windows::Win32::UI::WindowsAndMessaging::ChildWindowFromPointEx;
use windows::Win32::UI::WindowsAndMessaging::FindWindowExW;
use windows::Win32::UI::WindowsAndMessaging::GetNextDlgTabItem;
use windows::Win32::UI::WindowsAndMessaging::GetWindowTextW;
use windows::core::w;

struct Shown {
	window: WindowsWindow,
	surface: NativeSurface<WindowsBackend>,
}

fn show(root: &Element) -> Shown {
	let window = WindowsWindow::new("Order", 480, 480).unwrap();
	let mut backend = WindowsBackend::new().unwrap();
	backend.set_dpi(window.dpi());
	let mut surface = NativeSurface::new(backend);
	let (width, height) = window.client_size().unwrap();
	surface.set_viewport(width, height);
	surface.set_root(root);
	window
		.mount(surface.backend(), surface.root().unwrap())
		.unwrap();
	window.show();
	window.pump_messages();
	Shown { window, surface }
}

impl Shown {
	fn title(window: HWND) -> String {
		let mut text = [0_u16; 32];
		// SAFETY: The window is alive, and the buffer states its own length.
		let length = unsafe { GetWindowTextW(window, &mut text) };
		String::from_utf16_lossy(&text[..usize::try_from(length).unwrap()])
	}

	/// The buttons Tab visits, from the first until it comes round.
	fn tab_stops(&self) -> Vec<String> {
		let next = |after: Option<HWND>| {
			// SAFETY: Both windows belong to this thread.
			unsafe { GetNextDlgTabItem(self.window.handle(), after, false) }.unwrap()
		};
		let first = next(None);
		let mut stops = vec![Self::title(first)];
		let mut stop = next(Some(first));

		while stop != first {
			stops.push(Self::title(stop));
			stop = next(Some(stop));
		}

		stops
	}

	/// The color shown at this point, as `0x00BBGGRR`. The window clips its
	/// children out of what it draws itself, so `GetDC` has no pixel of theirs.
	fn color(&self, x: i32, y: i32) -> u32 {
		let scale = self.window.dpi() as f32 / 96.0;
		// SAFETY: The window belongs to this thread, and gets its context back.
		unsafe {
			let context = GetDCEx(Some(self.window.handle()), None, DCX_CACHE);
			let color = GetPixel(
				context,
				(x as f32 * scale) as i32,
				(y as f32 * scale) as i32,
			);
			ReleaseDC(Some(self.window.handle()), context);
			color.0
		}
	}

	/// The button a click at this point reaches.
	fn at(&self, x: i32, y: i32) -> String {
		let scale = self.window.dpi() as f32 / 96.0;
		let mut point = POINT {
			x: (x as f32 * scale) as i32,
			y: (y as f32 * scale) as i32,
		};
		let mut window = self.window.handle();

		loop {
			// SAFETY: Every window here belongs to this thread.
			let child = unsafe { ChildWindowFromPointEx(window, point, CWP_SKIPINVISIBLE) };

			if child.is_invalid() || child == window {
				return Self::title(window);
			}

			let mut points = [point];
			// SAFETY: As above; the slice outlives the call.
			unsafe {
				windows::Win32::Graphics::Gdi::MapWindowPoints(
					Some(window),
					Some(child),
					&mut points,
				)
			};
			[point] = points;
			window = child;
		}
	}
}

#[test]
fn tab_goes_down_the_screen_also_after_a_change() {
	let row = |names: &[&str]| {
		View()
			.class("flex-row gap-2")
			.children(names.iter().map(|name| Button(*name)).collect::<Vec<_>>())
	};
	let mut shown = show(
		&View()
			.class("gap-2 p-4")
			.child(row(&["One", "Two"]))
			.child(ScrollView().class("h-24").child(row(&["Three", "Four"])))
			.child(Button("Five")),
	);
	assert_eq!(shown.tab_stops(), ["One", "Two", "Three", "Four", "Five"]);

	shown.surface.set_root(
		&View()
			.class("gap-2 p-4")
			.child(row(&["One", "More", "Two"]))
			.child(ScrollView().class("h-24").child(row(&["Three", "Four"])))
			.child(Button("Five")),
	);
	shown.window.pump_messages();
	assert_eq!(
		shown.tab_stops(),
		["One", "More", "Two", "Three", "Four", "Five"]
	);
}

#[test]
fn a_later_element_still_covers_an_earlier_one() {
	let shown = show(
		&View()
			.class("w-full h-full")
			.child(Button("Under").class("absolute left-0 top-0 w-40 h-20"))
			.child(Button("Over").class("absolute left-10 top-5 w-40 h-20"))
			.child(Button("Beside").class("absolute left-0 top-40 w-40 h-20")),
	);
	assert_eq!(shown.at(5, 5), "Under");
	assert_eq!(shown.at(60, 40), "Over");
	assert_eq!(shown.at(20, 180), "Beside");
	assert_eq!(shown.tab_stops(), ["Over", "Under", "Beside"]);
}

/// The first button control inside a window.
fn button(window: HWND) -> Option<HWND> {
	let mut last = None;

	loop {
		// SAFETY: Every window here belongs to this thread.
		let child = unsafe { FindWindowExW(Some(window), last, None, None) }.ok()?;
		// SAFETY: As above.
		let found =
			unsafe { FindWindowExW(Some(window), last, w!("Leptoskit.NativeButton"), None) }.ok();

		if let Some(found) = found.or_else(|| button(child)) {
			return Some(found);
		}

		last = Some(child);
	}
}

/// A button draws itself alone when the pointer comes over it.
#[test]
fn a_pressable_that_draws_itself_again_stays_behind_what_it_holds() {
	let shown = show(
		&View().class("w-full h-full").child(
			Pressable("Invoice 42")
				.class("w-40 h-20 p-4 rounded-lg bg-white")
				.on_press(|| {})
				.child(View().class("w-full h-full bg-[#ff0000]")),
		),
	);
	assert_eq!(shown.color(80, 40), 0x0000_00ff);

	let control = button(shown.window.handle()).expect("a pressable is a button");
	// SAFETY: The control belongs to this thread.
	let drawn = unsafe { RedrawWindow(Some(control), None, None, RDW_INVALIDATE | RDW_UPDATENOW) };
	assert!(drawn.as_bool());
	assert_eq!(shown.color(80, 40), 0x0000_00ff);
}
