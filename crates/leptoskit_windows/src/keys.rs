//! Key presses on their way to the application, before a control acts on them.

use std::rc::Rc;

use leptoskit_native::EventOutcome;
use leptoskit_native::KeyPress;
use leptoskit_native::NativeKind;
use leptoskit_yoga::NodeId;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::GA_ROOT;
use windows::Win32::UI::WindowsAndMessaging::GetAncestor;
use windows::Win32::UI::WindowsAndMessaging::MSG;
use windows::Win32::UI::WindowsAndMessaging::WM_KEYDOWN;
use windows::Win32::UI::WindowsAndMessaging::WM_SYSKEYDOWN;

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

	// SAFETY: The query accepts any window handle, live or not.
	let window = unsafe { GetAncestor(message.hwnd, GA_ROOT) };
	let widget = crate::events::widget_around(message.hwnd)
		.or_else(|| crate::overlay::shown_in(window))
		.or_else(|| (window == host).then(root).flatten());
	let Some(widget) = widget.filter(|widget| widget.interactive()) else {
		return false;
	};

	if in_open_list(&widget) {
		return false;
	}

	let Some(listener) = widget.sink.key_listener() else {
		return false;
	};

	key_press(message).is_some_and(|press| listener(widget.id, &press) == EventOutcome::Handled)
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
