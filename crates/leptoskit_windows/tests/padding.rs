//! Text stays away from the edges of its element by the element's padding.
#![cfg(target_os = "windows")]
#![allow(unsafe_code, reason = "the controls are found through Win32 calls")]

use leptoskit_native::Element;
use leptoskit_native::NativeSurface;
use leptoskit_native::components::*;
use leptoskit_windows::WindowsBackend;
use leptoskit_windows::WindowsWindow;
use windows::Win32::Foundation::HWND;
use windows::Win32::Foundation::LPARAM;
use windows::Win32::Foundation::POINT;
use windows::Win32::Foundation::RECT;
use windows::Win32::Foundation::WPARAM;
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::UI::Controls::EM_GETRECT;
use windows::Win32::UI::Input::KeyboardAndMouse::GetFocus;
use windows::Win32::UI::WindowsAndMessaging::EnumChildWindows;
use windows::Win32::UI::WindowsAndMessaging::GetClassNameW;
use windows::Win32::UI::WindowsAndMessaging::GetClientRect;
use windows::Win32::UI::WindowsAndMessaging::GetParent;
use windows::Win32::UI::WindowsAndMessaging::GetWindowRect;
use windows::Win32::UI::WindowsAndMessaging::SendMessageW;
use windows::Win32::UI::WindowsAndMessaging::WM_LBUTTONDOWN;
use windows::core::BOOL;

struct Shown {
	window: WindowsWindow,
	_surface: NativeSurface<WindowsBackend>,
	/// Pixels in a layout unit.
	scale: f32,
}

fn show(root: &Element) -> Shown {
	let window = WindowsWindow::new("Padding", 480, 320).unwrap();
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
	Shown {
		scale: window.dpi() as f32 / 96.0,
		window,
		_surface: surface,
	}
}

impl Shown {
	/// The window's only control of this class.
	fn control(&self, class: &str) -> HWND {
		struct Search<'a> {
			class: &'a str,
			found: Option<HWND>,
		}

		unsafe extern "system" fn visit(window: HWND, search: LPARAM) -> BOOL {
			// SAFETY: `control` passes a live `Search` for the length of the call.
			let search = unsafe { &mut *(search.0 as *mut Search<'_>) };
			let mut class = [0_u16; 32];
			// SAFETY: The window is alive, and the buffer states its length.
			let length = unsafe { GetClassNameW(window, &mut class) };
			let class = String::from_utf16_lossy(&class[..usize::try_from(length).unwrap()]);

			if class.eq_ignore_ascii_case(search.class) {
				search.found = Some(window);
			}

			search.found.is_none().into()
		}

		let mut search = Search { class, found: None };
		// SAFETY: `search` outlives the enumeration, which ends early on a
		// match.
		let _ = unsafe {
			EnumChildWindows(
				Some(self.window.handle()),
				Some(visit),
				LPARAM((&raw mut search) as isize),
			)
		};
		search.found.expect("the window has the control")
	}

	/// The space between a control and the edges of its element, in layout
	/// units: left, top, right, and bottom.
	fn space_around(&self, control: HWND) -> [f32; 4] {
		let mut inner = RECT::default();
		let mut outer = RECT::default();
		let mut corner = POINT::default();
		// SAFETY: Both windows are alive and belong to this thread.
		unsafe {
			let frame = GetParent(control).unwrap();
			GetWindowRect(control, &raw mut inner).unwrap();
			GetClientRect(frame, &raw mut outer).unwrap();
			corner.x = inner.left;
			corner.y = inner.top;
			assert!(ScreenToClient(frame, &raw mut corner).as_bool());
		}
		let (width, height) = (inner.right - inner.left, inner.bottom - inner.top);
		[
			corner.x,
			corner.y,
			outer.right - corner.x - width,
			outer.bottom - corner.y - height,
		]
		.map(|pixels| pixels as f32 / self.scale)
	}
}

#[test]
fn a_label_keeps_its_padding() {
	let shown = show(&View().child(Text("Name").class("w-60 h-40 pt-3 pr-10 pb-2 pl-6")));

	assert_eq!(
		shown.space_around(shown.control("Static")),
		[24.0, 12.0, 40.0, 8.0]
	);
}

/// The scroll bar of a long field stays at its edge, so the control has the
/// whole box and keeps the padding inside.
#[test]
fn a_long_field_keeps_its_padding_inside() {
	let shown = show(
		&View().child(
			TextArea()
				.aria_label("Name")
				.class("w-60 h-40 pt-3 pr-10 pb-2 pl-6 border border-slate-400"),
		),
	);
	let field = shown.control("Edit");
	assert_eq!(shown.space_around(field), [1.0; 4]);

	let mut text = RECT::default();
	let mut client = RECT::default();
	// SAFETY: The field belongs to this thread, and both rectangles outlive
	// the calls.
	unsafe {
		SendMessageW(
			field,
			EM_GETRECT,
			None,
			Some(LPARAM((&raw mut text) as isize)),
		);
		GetClientRect(field, &raw mut client).unwrap();
	}
	let [left, top, right, bottom] = [
		text.left,
		text.top,
		client.right - text.right,
		client.bottom - text.bottom,
	]
	.map(|pixels| pixels as f32 / shown.scale);
	assert_eq!([left, top, right], [24.0, 12.0, 40.0]);
	// The control may leave out a last line that doesn't fit.
	assert!(bottom >= 8.0, "{bottom}");
}

#[test]
fn a_field_centers_its_line_and_takes_clicks_beside_it() {
	let shown = show(&View().child(TextInput().aria_label("Name").class("w-60 h-20 pr-10 pl-6")));
	let field = shown.control("Edit");
	let [left, top, right, bottom] = shown.space_around(field);

	assert_eq!([left, right], [24.0, 40.0]);
	assert!(top > 20.0 && (top - bottom).abs() <= 1.0, "{top} {bottom}");

	// SAFETY: The field and its frame belong to this thread.
	unsafe {
		assert_ne!(GetFocus(), field);
		SendMessageW(
			GetParent(field).unwrap(),
			WM_LBUTTONDOWN,
			Some(WPARAM(1)),
			Some(LPARAM(0)),
		);
		assert_eq!(GetFocus(), field);
	}
}
