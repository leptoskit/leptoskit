//! Which scroll bars a page has, and what makes it scroll.
#![cfg(target_os = "windows")]
#![allow(unsafe_code, reason = "a window's bars are read through Win32 calls")]

use std::cell::Cell;
use std::rc::Rc;

use leptoskit_native::Element;
use leptoskit_native::NativeEvent;
use leptoskit_native::NativeSurface;
use leptoskit_native::components::*;
use leptoskit_windows::WindowsBackend;
use leptoskit_windows::WindowsWindow;
use windows::Win32::Foundation::HWND;
use windows::Win32::Foundation::LPARAM;
use windows::Win32::Foundation::RECT;
use windows::Win32::Foundation::WPARAM;
use windows::Win32::UI::Input::KeyboardAndMouse::SetFocus;
use windows::Win32::UI::Input::KeyboardAndMouse::VIRTUAL_KEY;
use windows::Win32::UI::Input::KeyboardAndMouse::VK_DOWN;
use windows::Win32::UI::Input::KeyboardAndMouse::VK_END;
use windows::Win32::UI::Input::KeyboardAndMouse::VK_HOME;
use windows::Win32::UI::Input::KeyboardAndMouse::VK_NEXT;
use windows::Win32::UI::Input::KeyboardAndMouse::VK_PRIOR;
use windows::Win32::UI::Input::KeyboardAndMouse::VK_UP;
use windows::Win32::UI::WindowsAndMessaging::GWL_STYLE;
use windows::Win32::UI::WindowsAndMessaging::GetParent;
use windows::Win32::UI::WindowsAndMessaging::GetWindowLongW;
use windows::Win32::UI::WindowsAndMessaging::GetWindowRect;
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;
use windows::Win32::UI::WindowsAndMessaging::WM_KEYDOWN;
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

/// A page with a button at its top and two below what is in view, one of them
/// in a page of its own.
fn long_page() -> Element {
	ScrollView()
		.class("w-full h-full")
		.child(Button("Top").class("h-10 shrink-0"))
		.child(View().class("h-[2000px] shrink-0"))
		.child(Button("Below").class("h-10 shrink-0"))
		.child(
			ScrollView()
				.class("w-full h-[100px] shrink-0")
				.child(View().class("h-[400px] shrink-0"))
				.child(Button("Inside").class("h-10 shrink-0")),
		)
}

#[test]
fn a_page_scrolls_to_the_control_with_focus() {
	let window = WindowsWindow::new("Scroll", 480, 480).unwrap();
	let mut backend = WindowsBackend::new().unwrap();
	backend.set_dpi(window.dpi());
	let mut surface = NativeSurface::new(backend);
	let (width, height) = window.client_size().unwrap();
	surface.set_viewport(width, height);
	surface.set_root(&long_page());
	let scrolls = Rc::new(Cell::new(0));
	let heard = Rc::clone(&scrolls);
	surface
		.backend_mut()
		.set_event_listener(Rc::new(move |_, event| {
			if matches!(event, NativeEvent::Scroll { .. }) {
				heard.set(heard.get() + 1);
			}
		}));
	let page = surface.root().unwrap();
	window.mount(surface.backend(), page).unwrap();
	window.show();
	window.pump_messages();

	let &[top, _, below, inner] = surface.children(page) else {
		panic!("the page has four children");
	};
	let inside = surface.children(inner)[1];
	let view = |node| {
		let document = surface.backend().scroll_document(node).unwrap();
		// SAFETY: The page belongs to this thread.
		let frame = unsafe { GetParent(document) }.unwrap();
		bounds(frame)
	};
	let button = |node| bounds(surface.backend().control(node).unwrap());
	let focus = |node| {
		// SAFETY: The control belongs to this thread.
		unsafe { SetFocus(surface.backend().control(node)) }.unwrap();
		window.pump_messages();
	};

	focus(top);
	assert_eq!(button(top).top, view(page).top);
	assert_eq!(scrolls.take(), 0, "it was in view");

	focus(below);
	assert_eq!(button(below).bottom, view(page).bottom);
	assert_eq!(scrolls.take(), 1);

	focus(inside);
	assert_eq!(button(inside).bottom, view(inner).bottom);
	assert_eq!(view(inner).bottom, view(page).bottom);
	assert_eq!(scrolls.take(), 2, "both pages moved");

	focus(top);
	assert_eq!(button(top).top, view(page).top);
}

#[test]
fn keys_scroll_a_page() {
	let window = WindowsWindow::new("Scroll", 480, 480).unwrap();
	let mut backend = WindowsBackend::new().unwrap();
	backend.set_dpi(window.dpi());
	let mut surface = NativeSurface::new(backend);
	let (width, height) = window.client_size().unwrap();
	surface.set_viewport(width, height);
	surface.set_root(
		&View().class("w-full h-full").child(Button("Back")).child(
			ScrollView()
				.class("w-full h-[300px]")
				.child(TextInput().aria_label("Search").class("shrink-0"))
				.child(View().class("h-[2000px] shrink-0")),
		),
	);
	let root = surface.root().unwrap();
	window.mount(surface.backend(), root).unwrap();
	window.show();
	window.pump_messages();

	let page = surface.children(root)[1];
	let document = surface.backend().scroll_document(page).unwrap();
	let start = bounds(document).top;
	let control = |node| surface.backend().control(node).unwrap();
	let button = control(surface.children(root)[0]);
	let field = control(surface.children(page)[0]);
	let press = |window_with_focus: HWND, key: VIRTUAL_KEY| {
		// SAFETY: The window belongs to this thread.
		unsafe {
			let key = WPARAM(usize::from(key.0));
			PostMessageW(Some(window_with_focus), WM_KEYDOWN, key, LPARAM(1)).unwrap();
		}
		window.pump_messages();

		start - bounds(document).top
	};

	// With no control in focus the keys go to the window.
	let below = press(window.handle(), VK_NEXT);
	assert!(below > 100, "Page Down shows what is below, by {below}");
	assert_eq!(press(window.handle(), VK_PRIOR), 0);

	// A button has no use for them either.
	assert_eq!(press(button, VK_DOWN), 20);
	assert_eq!(press(button, VK_UP), 0);
	let end = press(button, VK_END);
	assert!(end > 1000, "End shows the end, by {end}");
	assert_eq!(press(button, VK_HOME), 0);

	// A field moves its caret with some of them.
	assert_eq!(press(field, VK_END), 0);
	assert_eq!(press(field, VK_DOWN), 0);
	assert_eq!(press(field, VK_NEXT), below);
}

/// Where a window is on the screen.
fn bounds(window: HWND) -> RECT {
	let mut bounds = RECT::default();
	// SAFETY: The call fills a local.
	unsafe { GetWindowRect(window, &raw mut bounds) }.unwrap();

	bounds
}
