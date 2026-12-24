//! The application hears of focus it moves itself, as it does of focus the
//! person moves.
#![cfg(target_os = "windows")]
#![allow(unsafe_code, reason = "focus is moved through Win32 calls")]

use std::cell::RefCell;
use std::rc::Rc;

use leptoskit_native::Element;
use leptoskit_native::NativeEvent;
use leptoskit_native::NativeSurface;
use leptoskit_native::components::*;
use leptoskit_windows::WindowsBackend;
use leptoskit_windows::WindowsWindow;
use windows::Win32::Foundation::LPARAM;
use windows::Win32::Foundation::WPARAM;
use windows::Win32::UI::Input::KeyboardAndMouse::GetActiveWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::GetFocus;
use windows::Win32::UI::Input::KeyboardAndMouse::SetFocus;
use windows::Win32::UI::Input::KeyboardAndMouse::VK_TAB;
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;
use windows::Win32::UI::WindowsAndMessaging::WM_KEYDOWN;

#[test]
fn focus_the_app_moves_is_reported_once_the_batch_is_done() {
	let tree = |request: Option<u64>, second: bool| -> Element {
		let first = Button("One").with_props(|props| props.focus_request = None);
		let root = View().class("p-4 gap-2").child(first);

		if second {
			root.child(Button("Two").with_props(|props| props.focus_request = request))
		} else {
			root
		}
	};
	let window = WindowsWindow::new("Focus", 480, 320).unwrap();
	let mut backend = WindowsBackend::new().unwrap();
	backend.set_dpi(window.dpi());
	let mut surface = NativeSurface::new(backend);
	let heard = Rc::new(RefCell::new(Vec::new()));
	let listener = Rc::clone(&heard);
	surface
		.backend_mut()
		.set_event_listener(Rc::new(move |node, event| {
			listener.borrow_mut().push((node, event));
		}));
	let (width, height) = window.client_size().unwrap();
	surface.set_viewport(width, height);
	surface.set_root(&tree(None, true));
	let root = surface.root().unwrap();
	let &[one, two] = surface.children(root) else {
		panic!("the root has two children");
	};
	window.mount(surface.backend(), root).unwrap();
	window.show();
	window.pump_messages();

	// SAFETY: The control belongs to this thread.
	unsafe { SetFocus(surface.backend().control(one)) }.unwrap();
	window.pump_messages();
	assert_eq!(heard.take().last(), Some(&(one, NativeEvent::Focus)));

	surface.set_root(&tree(Some(1), true));
	assert_eq!(heard.take(), [], "nothing is heard inside a batch");
	window.pump_messages();
	assert_eq!(
		heard.take(),
		[(one, NativeEvent::Blur), (two, NativeEvent::Focus)]
	);

	// An element that is gone has nobody to tell, and leaves the keyboard with
	// the window it was in, where Tab goes on from.
	surface.set_root(&tree(None, false));
	window.pump_messages();
	assert!(heard.take().iter().all(|(node, _)| *node != two));
	// SAFETY: The queries read this thread's state, and the window is its own.
	unsafe {
		assert_eq!(
			(GetFocus(), GetActiveWindow()),
			(window.handle(), window.handle())
		);
		PostMessageW(
			Some(GetFocus()),
			WM_KEYDOWN,
			WPARAM(usize::from(VK_TAB.0)),
			LPARAM(1),
		)
		.unwrap();
	}
	window.pump_messages();
	assert_eq!(heard.take(), [(one, NativeEvent::Focus)]);
}
