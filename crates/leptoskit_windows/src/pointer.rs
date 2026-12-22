//! Tooltips, hovering, and secondary clicks on the widgets that ask for them.

use std::rc::Rc;
use std::rc::Weak;

use leptoskit_native::NativeEvent;
use leptoskit_native::NativeKind;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::UI::Controls::*;
use windows::Win32::UI::Input::KeyboardAndMouse::TME_LEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::TRACKMOUSEEVENT;
use windows::Win32::UI::Input::KeyboardAndMouse::TrackMouseEvent;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::PCWSTR;
use windows::core::PWSTR;

use crate::backend::Widget;

/// How wide a tooltip grows before its text wraps, in points.
const TOOLTIP_WIDTH: f32 = 320.0;

/// A system tooltip for one window, taken down when dropped.
pub(crate) struct Tooltip {
	hwnd: HWND,
	text: String,
}

impl Tooltip {
	/// Shows `text` while the pointer rests over `tool`. `None` when Windows
	/// cannot make one, since an app reads the same without its hints.
	fn new(tool: HWND, text: &str, scale: f32) -> Option<Self> {
		let mut wide: Vec<u16> = text.encode_utf16().chain([0]).collect();
		// SAFETY: Every argument outlives these synchronous calls, and the
		// tooltip copies its text. It listens through its own subclass of
		// `tool`, which Windows removes with whichever window goes first.
		unsafe {
			let hwnd = CreateWindowExW(
				WS_EX_TOPMOST | WS_EX_TRANSPARENT,
				TOOLTIPS_CLASSW,
				PCWSTR::null(),
				WS_POPUP | WINDOW_STYLE(TTS_ALWAYSTIP | TTS_NOPREFIX),
				CW_USEDEFAULT,
				CW_USEDEFAULT,
				CW_USEDEFAULT,
				CW_USEDEFAULT,
				None,
				None,
				None,
				None,
			)
			.ok()?;
			let info = TTTOOLINFOW {
				cbSize: size_of::<TTTOOLINFOW>() as u32,
				uFlags: TTF_IDISHWND | TTF_SUBCLASS,
				hwnd: tool,
				uId: tool.0 as usize,
				lpszText: PWSTR(wide.as_mut_ptr()),
				..Default::default()
			};
			SendMessageW(
				hwnd,
				TTM_ADDTOOLW,
				None,
				Some(LPARAM(&raw const info as isize)),
			);
			SendMessageW(
				hwnd,
				TTM_SETMAXTIPWIDTH,
				None,
				Some(LPARAM((TOOLTIP_WIDTH * scale) as isize)),
			);

			Some(Self {
				hwnd,
				text: text.to_owned(),
			})
		}
	}
}

impl Drop for Tooltip {
	fn drop(&mut self) {
		// SAFETY: This thread made the window, and nothing else destroys it.
		unsafe {
			let _ = DestroyWindow(self.hwnd);
		}
	}
}

/// Matches a widget's tooltip to its props.
pub(crate) fn sync_tooltip(widget: &Widget) {
	let text = widget.props.borrow().tooltip.clone();
	let mut tooltip = widget.tooltip.borrow_mut();

	if tooltip.as_ref().map(|tooltip| &tooltip.text) == text.as_ref() {
		return;
	}

	*tooltip = text.and_then(|text| {
		Tooltip::new(
			widget.control.unwrap_or(widget.frame),
			&text,
			widget.scale(),
		)
	});
}

/// Reports what the pointer does over a widget's window. `Some` answers the
/// message in place of the window's own procedure.
pub(crate) fn message(
	widget: &Rc<Widget>,
	hwnd: HWND,
	message: u32,
	lparam: LPARAM,
) -> Option<LRESULT> {
	match message {
		WM_MOUSEMOVE => {
			moved(widget, hwnd);
			None
		}
		WM_MOUSELEAVE => {
			left(widget);
			None
		}
		WM_CONTEXTMENU => context_menu(widget, lparam),
		_ => None,
	}
}

/// The widget and those around it, innermost first.
fn outward(widget: &Rc<Widget>) -> impl Iterator<Item = Rc<Widget>> {
	std::iter::successors(Some(Rc::clone(widget)), |widget| {
		widget.parent.borrow().upgrade()
	})
}

fn moved(widget: &Rc<Widget>, hwnd: HWND) {
	let under: Vec<_> = outward(widget)
		.filter(|widget| widget.props.borrow().tracks_hover.is_some())
		.collect();

	if under.is_empty() && widget.sink.pointed.borrow().is_empty() {
		return;
	}

	let mut track = TRACKMOUSEEVENT {
		cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
		dwFlags: TME_LEAVE,
		hwndTrack: hwnd,
		dwHoverTime: 0,
	};
	// SAFETY: The structure matches its declared size and the window is live
	// while it handles this message. Windows drops the request after the one
	// `WM_MOUSELEAVE` it answers with, so each move asks again.
	unsafe {
		let _ = TrackMouseEvent(&raw mut track);
	}
	settle(widget, &under);
}

/// The pointer left one window, perhaps for another inside the same widget,
/// whose own `WM_MOUSEMOVE` follows. Only widgets it is no longer over hear
/// of it, so moving onto a row's button never ends the row's hover.
fn left(widget: &Rc<Widget>) {
	let mut point = POINT::default();
	// SAFETY: These queries accept any window handle, live or not.
	let over = unsafe {
		GetCursorPos(&raw mut point)
			.is_ok()
			.then(|| WindowFromPoint(point))
	};
	let under: Vec<_> = pointed(widget)
		.into_iter()
		.filter(|widget| {
			// SAFETY: As above.
			over.is_some_and(|over| unsafe { IsChild(widget.composition, over).as_bool() })
		})
		.collect();
	settle(widget, &under);
}

fn pointed(widget: &Widget) -> Vec<Rc<Widget>> {
	widget
		.sink
		.pointed
		.borrow()
		.iter()
		.filter_map(Weak::upgrade)
		.collect()
}

/// Makes `under` the widgets the pointer is over and tells each one that
/// changed. No borrow is held while listeners run, since they may replace
/// any widget.
fn settle(widget: &Widget, under: &[Rc<Widget>]) {
	let before = pointed(widget);
	*widget.sink.pointed.borrow_mut() = under.iter().map(Rc::downgrade).collect();
	let among = |widgets: &[Rc<Widget>], widget: &Rc<Widget>| {
		widgets.iter().any(|other| Rc::ptr_eq(other, widget))
	};

	for widget in before.iter().filter(|widget| !among(under, widget)) {
		widget
			.sink
			.emit(widget, NativeEvent::Hover { entered: false });
	}

	for widget in under.iter().rev().filter(|widget| !among(&before, widget)) {
		widget
			.sink
			.emit(widget, NativeEvent::Hover { entered: true });
	}
}

/// Reports a secondary click, or the keyboard's menu key, to the innermost
/// widget that shows a menu. A text field keeps its own editing menu unless
/// it asks.
fn context_menu(widget: &Rc<Widget>, lparam: LPARAM) -> Option<LRESULT> {
	let tracks = |widget: &Rc<Widget>| widget.props.borrow().tracks_context_menu == Some(true);
	let edits = matches!(
		widget.kind,
		NativeKind::TextInput
			| NativeKind::TextArea
			| NativeKind::PasswordInput
			| NativeKind::NumberInput
	);

	if edits && !tracks(widget) {
		return None;
	}

	let target = outward(widget).find(tracks)?;
	let mut point = POINT {
		x: i32::from((lparam.0 & 0xffff) as u16 as i16),
		y: i32::from(((lparam.0 >> 16) & 0xffff) as u16 as i16),
	};
	// SAFETY: Both rectangles are local, and the windows are this thread's.
	unsafe {
		// The menu key sends no point, so the menu opens under the widget.
		if lparam.0 == -1 {
			let mut frame = RECT::default();
			GetWindowRect(target.frame, &raw mut frame).ok()?;
			point = POINT {
				x: frame.left,
				y: frame.bottom,
			};
		}

		let _ = ScreenToClient(target.host.get(), &raw mut point);
	}
	let scale = target.scale();
	target.sink.emit(
		&target,
		NativeEvent::ContextMenu {
			x: point.x as f32 / scale,
			y: point.y as f32 / scale,
		},
	);

	Some(LRESULT(0))
}
