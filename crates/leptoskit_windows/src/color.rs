//! A `ColorPicker`: a button in the color it holds, which opens the color
//! dialog of Windows.

use std::cell::Cell;
use std::rc::Rc;

use leptoskit_native::Color;
use leptoskit_native::NativeEvent;
use leptoskit_native::NativeProps;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::Controls::Dialogs::*;
use windows::Win32::UI::Controls::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::backend::Widget;
use crate::drawing::Brush;
use crate::drawing::rgb;

thread_local! {
	/// The colors a person has put together in the dialog, which it offers
	/// again.
	static OWN: Cell<[COLORREF; 16]> = const { Cell::new([COLORREF(0x00ff_ffff); 16]) };
}

/// The app's color, or black without one, as in a browser.
pub(crate) fn shown(props: &NativeProps) -> Color {
	props
		.value
		.as_deref()
		.and_then(Color::hex)
		.unwrap_or(Color::rgba(0, 0, 0, 255))
}

/// A color as the app writes it.
pub(crate) fn hex(color: Color) -> String {
	format!(
		"#{:02x}{:02x}{:02x}",
		color.red(),
		color.green(),
		color.blue()
	)
}

/// Lets a person pick another color, and tells the app which.
pub(crate) fn choose(widget: &Rc<Widget>, control: HWND) {
	let color = shown(&widget.props.borrow());
	let mut own = OWN.get();
	// SAFETY: The queried windows and the buffer of colors outlive the dialog,
	// which runs the messages of this thread until a person closes it. No state
	// of the widget is borrowed meanwhile.
	let picked = unsafe {
		let mut dialog = CHOOSECOLORW {
			lStructSize: size_of::<CHOOSECOLORW>() as u32,
			hwndOwner: GetAncestor(control, GA_ROOT),
			rgbResult: rgb(color),
			lpCustColors: own.as_mut_ptr(),
			Flags: CC_RGBINIT | CC_FULLOPEN,
			..Default::default()
		};
		ChooseColorW(&raw mut dialog)
			.as_bool()
			.then_some(dialog.rgbResult)
	};
	OWN.set(own);

	if let Some(picked) = picked.filter(|picked| *picked != rgb(color)) {
		let [red, green, blue, _] = picked.0.to_le_bytes();
		let value = hex(Color::rgba(red, green, blue, 255));
		crate::events::propose(widget, NativeEvent::Change { value });
	}
}

/// Draws the button.
pub(crate) fn draw(widget: &Widget, draw: &DRAWITEMSTRUCT) {
	let color = shown(&widget.props.borrow());
	let mut space = draw.rcItem;
	let inset = (3.0 * widget.scale()).round() as i32;

	// SAFETY: Windows lends the DC for this synchronous call.
	unsafe {
		FillRect(draw.hDC, &raw const space, widget.brush.borrow().0);
		let _ = InflateRect(&raw mut space, -inset, -inset);
		FillRect(draw.hDC, &raw const space, Brush::new(color).0);
		FrameRect(draw.hDC, &raw const space, GetSysColorBrush(COLOR_GRAYTEXT));

		if draw.itemState.0 & ODS_FOCUS.0 != 0 {
			let _ = DrawFocusRect(draw.hDC, &raw const draw.rcItem);
		}
	}
}
