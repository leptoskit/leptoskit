//! Key presses on their way to the application, before a control acts on them.

use std::rc::Rc;

use leptoskit_native::EventOutcome;
use leptoskit_native::KeyPress;
use leptoskit_native::NativeKind;
use leptoskit_yoga::NodeId;
use windows::Win32::Foundation::HWND;
use windows::Win32::Foundation::WPARAM;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::GA_ROOT;
use windows::Win32::UI::WindowsAndMessaging::GetAncestor;
use windows::Win32::UI::WindowsAndMessaging::MSG;
use windows::Win32::UI::WindowsAndMessaging::SB_BOTTOM;
use windows::Win32::UI::WindowsAndMessaging::SB_LINEDOWN;
use windows::Win32::UI::WindowsAndMessaging::SB_LINEUP;
use windows::Win32::UI::WindowsAndMessaging::SB_PAGEDOWN;
use windows::Win32::UI::WindowsAndMessaging::SB_PAGEUP;
use windows::Win32::UI::WindowsAndMessaging::SB_TOP;
use windows::Win32::UI::WindowsAndMessaging::SendMessageW;
use windows::Win32::UI::WindowsAndMessaging::WM_KEYDOWN;
use windows::Win32::UI::WindowsAndMessaging::WM_SYSKEYDOWN;
use windows::Win32::UI::WindowsAndMessaging::WM_VSCROLL;

use crate::backend::Widget;

/// A UI-thread callback receiving each key before a control acts on it, which
/// says whether the application took it.
pub type KeyListener = Rc<dyn Fn(NodeId, &KeyPress) -> EventOutcome>;

/// Offers a key message to the application at the element with focus, and says
/// whether it took it. With no focus the key goes to the overlay the message
/// is for, or else to `host`'s root.
pub(crate) fn offer(message: &MSG, host: HWND, root: impl FnOnce() -> Option<Rc<Widget>>) -> bool {
	if !matches!(message.message, WM_KEYDOWN | WM_SYSKEYDOWN) {
		return false;
	}

	let Some(widget) = focused(message, host, root) else {
		return false;
	};

	if in_open_list(&widget) {
		return false;
	}

	let Some(listener) = widget.sink.key_listener() else {
		return false;
	};

	let _guard = widget.sink.enter_callback();
	key_press(message).is_some_and(|press| listener(widget.id, &press) == EventOutcome::Handled)
}

/// The element a key message is for.
fn focused(
	message: &MSG,
	host: HWND,
	root: impl FnOnce() -> Option<Rc<Widget>>,
) -> Option<Rc<Widget>> {
	// SAFETY: The query accepts any window handle, live or not.
	let window = unsafe { GetAncestor(message.hwnd, GA_ROOT) };

	crate::events::widget_around(message.hwnd)
		.or_else(|| crate::overlay::shown_in(window))
		.or_else(|| (window == host).then(root).flatten())
		.filter(|widget| widget.interactive())
}

/// Scrolls the page around the element with focus by a key the element has no
/// use for, and says whether it did. Without this, what holds no control
/// could not be read with the keyboard.
pub(crate) fn scroll(message: &MSG, host: HWND, root: impl FnOnce() -> Option<Rc<Widget>>) -> bool {
	if message.message != WM_KEYDOWN || [VK_SHIFT, VK_CONTROL, VK_MENU].into_iter().any(is_down) {
		return false;
	}

	let command = match VIRTUAL_KEY(message.wParam.0 as u16) {
		VK_PRIOR => SB_PAGEUP,
		VK_NEXT => SB_PAGEDOWN,
		VK_HOME => SB_TOP,
		VK_END => SB_BOTTOM,
		VK_UP => SB_LINEUP,
		VK_DOWN => SB_LINEDOWN,
		_ => return false,
	};
	let Some(widget) = focused(message, host, root) else {
		return false;
	};
	let is_free = match widget.kind {
		NativeKind::TextInput | NativeKind::PasswordInput | NativeKind::NumberInput => {
			matches!(command, SB_PAGEUP | SB_PAGEDOWN)
		}
		// These two move the choice.
		NativeKind::Radio => !matches!(command, SB_LINEUP | SB_LINEDOWN),
		NativeKind::Button
		| NativeKind::Pressable
		| NativeKind::Switch
		| NativeKind::Checkbox
		| NativeKind::ColorPicker
		| NativeKind::View
		| NativeKind::ScrollView
		| NativeKind::Modal
		| NativeKind::Popover => true,
		_ => false,
	};
	let Some(page) = is_free.then(|| page(&widget)).flatten() else {
		return false;
	};

	// SAFETY: The page's frame is live, and answers this as it does its own
	// scroll bar.
	unsafe {
		SendMessageW(
			page.frame,
			WM_VSCROLL,
			Some(WPARAM(command.0 as usize)),
			None,
		);
	}

	true
}

/// The page around a widget that has more to show than fits, or else the
/// first one in the same window.
fn page(widget: &Rc<Widget>) -> Option<Rc<Widget>> {
	let mut around = Rc::clone(widget);

	loop {
		if has_more(&around) {
			return Some(around);
		}

		let parent = around.parent.borrow().upgrade();
		let Some(parent) = parent.filter(|_| around.shell.is_none()) else {
			return first_page(&around);
		};
		around = parent;
	}
}

fn first_page(widget: &Widget) -> Option<Rc<Widget>> {
	widget
		.children
		.borrow()
		.iter()
		.filter(|child| child.shell.is_none() && child.visible())
		.find_map(|child| {
			if has_more(child) {
				Some(Rc::clone(child))
			} else {
				first_page(child)
			}
		})
}

/// Whether this is a page that is longer than what it shows.
fn has_more(widget: &Widget) -> bool {
	widget.document.is_some() && {
		let view = widget.viewport();
		widget.extent.get()[1] > view.bottom - view.top
	}
}

fn is_down(key: VIRTUAL_KEY) -> bool {
	// SAFETY: The query has no arguments that can be invalid.
	unsafe { GetKeyState(i32::from(key.0)) < 0 }
}

/// Whether the keys are an open list's own: Escape closes the list, and not
/// the dialog around it.
pub(crate) fn in_open_list(widget: &Widget) -> bool {
	widget.kind == NativeKind::Select && widget.control.is_some_and(crate::select::is_open)
}

/// A key as the application hears it, named the way the web names keys. A
/// modifier on its own has no name, and neither does a dead key or a key an
/// input method has taken.
fn key_press(message: &MSG) -> Option<KeyPress> {
	let key = VIRTUAL_KEY(message.wParam.0 as u16);
	let mut keyboard = [0_u8; 256];
	// SAFETY: The buffer has the 256 entries the call fills.
	unsafe { GetKeyboardState(&mut keyboard) }.ok()?;
	let held = |key: VIRTUAL_KEY| keyboard[usize::from(key.0)] & 0x80 != 0;
	let press = |key: String| KeyPress {
		key,
		ctrl: held(VK_CONTROL),
		alt: held(VK_MENU),
		shift: held(VK_SHIFT),
		meta: held(VK_LWIN) || held(VK_RWIN),
	};
	let name = match key {
		VK_RETURN => "Enter",
		VK_ESCAPE => "Escape",
		VK_TAB => "Tab",
		VK_BACK => "Backspace",
		VK_DELETE => "Delete",
		VK_UP => "ArrowUp",
		VK_DOWN => "ArrowDown",
		VK_LEFT => "ArrowLeft",
		VK_RIGHT => "ArrowRight",
		VK_HOME => "Home",
		VK_END => "End",
		VK_PRIOR => "PageUp",
		VK_NEXT => "PageDown",
		_ => "",
	};

	if !name.is_empty() {
		return Some(press(name.to_owned()));
	}

	if (VK_F1.0..=VK_F12.0).contains(&key.0) {
		return Some(press(format!("F{}", key.0 - VK_F1.0 + 1)));
	}

	let scan = (message.lParam.0 >> 16) as u32 & 0xff;

	// AltGr is control and alt at once, and writes a character of its own.
	if held(VK_CONTROL)
		&& held(VK_MENU)
		&& let Some(symbol) = character(key, scan, &keyboard)
	{
		return Some(KeyPress {
			ctrl: false,
			alt: false,
			..press(symbol)
		});
	}

	let mut plain = keyboard;

	for modifier in [
		VK_CONTROL,
		VK_LCONTROL,
		VK_RCONTROL,
		VK_MENU,
		VK_LMENU,
		VK_RMENU,
	] {
		plain[usize::from(modifier.0)] = 0;
	}

	character(key, scan, &plain).map(press)
}

/// The character a key writes in the keyboard's layout, if it writes one.
fn character(key: VIRTUAL_KEY, scan: u32, keyboard: &[u8; 256]) -> Option<String> {
	/// Leaves a dead key waiting for its letter as it was.
	const KEEP_STATE: u32 = 1 << 2;
	let mut text = [0_u16; 8];
	// SAFETY: Both buffers outlive the call, which is given their lengths.
	let length = unsafe {
		ToUnicode(
			u32::from(key.0),
			scan,
			Some(keyboard),
			&mut text,
			KEEP_STATE,
		)
	};
	let text = String::from_utf16(text.get(..usize::try_from(length).ok()?)?).ok()?;

	(!text.is_empty() && !text.contains(char::is_control)).then_some(text)
}
