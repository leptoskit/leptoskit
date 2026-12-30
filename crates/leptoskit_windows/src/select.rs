//! The drop-down list of a `Select`: a standard combo box whose lines are drawn
//! here, since some of them cannot be chosen.

use std::cell::Cell;
use std::cell::RefCell;
use std::rc::Rc;

use leptoskit_native::Color;
use leptoskit_native::FontWeight;
use leptoskit_native::NativeEvent;
use leptoskit_native::NativeProps;
use leptoskit_native::SelectRow;
use leptoskit_native::TextStyle;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::Controls::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::backend::Widget;
use crate::drawing::Brush;
use crate::drawing::Font;
use crate::drawing::draw_text;
use crate::drawing::faded;
use crate::drawing::rgb;

/// Tells a combo box to look at what a person did with it, once Windows has
/// finished with that itself.
pub(crate) const SETTLE: u32 = WM_APP + 2;

/// How many lines an open list shows before it scrolls.
const LINES: usize = 12;

/// The space around the text of the combo box and of its lines, in points.
const PADDING: [f32; 2] = [8.0, 6.0];

/// The lines of one list, and where a person is in them.
#[derive(Default)]
pub(crate) struct Lines {
	rows: RefCell<Vec<SelectRow>>,
	/// The line of the app's value.
	chosen: Cell<usize>,
	/// The line the arrow keys were at last.
	at: Cell<usize>,
	/// Whether the list closed and [`SETTLE`] is on its way.
	closed: Cell<bool>,
	/// Whether it closed without a choice.
	cancelled: Cell<bool>,
	/// Whether [`SETTLE`] is on its way.
	settling: Cell<bool>,
	/// The measures and the font [`layout`] last placed it with.
	placed: Cell<([i32; 6], isize)>,
}

impl Lines {
	/// Shows the app's options and the one it has chosen.
	pub fn configure(&self, control: HWND, props: &NativeProps) {
		let (rows, chosen) = props.select_rows();
		let changed = *self.rows.borrow() != rows;

		if changed {
			// SAFETY: The combo box copies each text during its call.
			unsafe {
				SendMessageW(control, CB_RESETCONTENT, None, None);

				for row in &rows {
					let label = crate::backend::wide(row.label());
					SendMessageW(
						control,
						CB_ADDSTRING,
						None,
						Some(LPARAM(label.as_ptr() as isize)),
					);
				}
			}
			*self.rows.borrow_mut() = rows;
		}

		if self.chosen.replace(chosen) != chosen || changed {
			self.show(control, chosen);
		}

		if let Some(list) = list_window(control) {
			// SAFETY: The list is live. Its lines and its scroll bar change
			// sides with the page, as the arrow of the combo box does.
			unsafe {
				let style = GetWindowLongW(list, GWL_EXSTYLE) as u32;
				let mirrored = if props.is_rtl() {
					style | WS_EX_LAYOUTRTL.0
				} else {
					style & !WS_EX_LAYOUTRTL.0
				};

				if style != mirrored {
					SetWindowLongW(list, GWL_EXSTYLE, mirrored as i32);
				}
			}
		}
	}

	/// Goes back to the app's value, unless a person is choosing just now.
	pub fn restore(&self, control: HWND) {
		if !is_open(control) && !self.settling.get() {
			self.show(control, self.chosen.get());
		}
	}

	fn show(&self, control: HWND, line: usize) {
		self.at.set(line);

		if current(control) != Some(line) {
			// SAFETY: The combo box is live, and tells nobody of this change.
			unsafe { SendMessageW(control, CB_SETCURSEL, Some(WPARAM(line)), None) };
		}
	}

	/// Moves off a line that cannot be chosen, onwards in the direction the
	/// person was going.
	fn step(&self, control: HWND) {
		let Some(line) = current(control) else {
			return;
		};
		let next = choosable(&self.rows.borrow(), line, line < self.at.get());

		if let Some(next) = next {
			self.show(control, next);
		}
	}
}

/// The nearest line to `line` that can be chosen, looking `backward` first or
/// last.
fn choosable(rows: &[SelectRow], line: usize, backward: bool) -> Option<usize> {
	let can = |line: &usize| {
		rows.get(*line)
			.is_some_and(|row: &SelectRow| row.proposes().is_some())
	};
	let before = (0..=line).rev().find(can);
	let after = (line..rows.len()).find(can);

	if backward {
		before.or(after)
	} else {
		after.or(before)
	}
}

/// Whether the list is on screen.
pub(crate) fn is_open(control: HWND) -> bool {
	// SAFETY: The query accepts any combo box.
	unsafe { SendMessageW(control, CB_GETDROPPEDSTATE, None, None) }.0 != 0
}

fn current(control: HWND) -> Option<usize> {
	// SAFETY: The query accepts any combo box. No line is a negative number.
	usize::try_from(unsafe { SendMessageW(control, CB_GETCURSEL, None, None) }.0).ok()
}

/// Follows what a person does with the list. The app hears of a choice after
/// Windows has dealt with it, because a combo box says that it closed before it
/// says what was chosen with the mouse.
pub(crate) fn command(widget: &Widget, control: HWND, notification: u32) {
	let Some(lines) = &widget.lines else {
		return;
	};

	match notification {
		CBN_SELENDOK => lines.cancelled.set(false),
		CBN_SELENDCANCEL => lines.cancelled.set(true),
		CBN_CLOSEUP => {
			lines.closed.set(true);
			settle_later(lines, control);
		}
		CBN_SELCHANGE => {
			// The mouse closes the list on the line it is over, and only the
			// keys go through the lines one by one.
			if !lines.closed.get() {
				lines.step(control);
			}

			if !is_open(control) {
				settle_later(lines, control);
			}
		}
		_ => {}
	}
}

fn settle_later(lines: &Lines, control: HWND) {
	if !lines.settling.replace(true) {
		// SAFETY: The combo box is live. A message without memory in it cannot
		// outlive anything.
		unsafe { PostMessageW(Some(control), SETTLE, WPARAM(0), LPARAM(0)) }
			.expect("Windows could not queue a list's choice");
	}
}

/// Tells the app what the person chose, and goes back to the app's value.
pub(crate) fn settle(widget: &Rc<Widget>, control: HWND) {
	let Some(lines) = &widget.lines else {
		return;
	};
	lines.settling.set(false);
	lines.closed.set(false);
	let cancelled = lines.cancelled.replace(false);

	if is_open(control) {
		return;
	}

	let line = current(control).filter(|line| !cancelled && *line != lines.chosen.get());
	let value = line.and_then(|line| {
		let rows = lines.rows.borrow();
		rows.get(line)
			.and_then(SelectRow::proposes)
			.map(str::to_owned)
	});

	match value {
		Some(value) => crate::events::propose(widget, NativeEvent::Change { value }),
		None => widget.restore_control(),
	}
}

/// Gives the combo box its place inside the frame and the height of its lines.
pub(crate) fn layout(widget: &Widget, control: HWND, space: RECT) {
	let Some(lines) = &widget.lines else {
		return;
	};
	let [width, height] = [space.right - space.left, space.bottom - space.top];
	let line = line_height(widget);
	let count = lines.rows.borrow().len().clamp(1, LINES);
	let list = line * i32::try_from(count).unwrap_or(1) + 2;
	let font = widget.font.borrow().0.0 as isize;
	let placed = ([space.left, space.top, width, height, line, list], font);

	// Placing it anew would close an open list.
	if lines.placed.replace(placed) == placed {
		return;
	}

	// SAFETY: The combo box and its list are live, and the queries fill local
	// buffers. A combo box is as tall as its closed line and its own frame, and
	// takes the height of its window for that of the open list.
	unsafe {
		SetWindowPos(
			control,
			Some(HWND_BOTTOM),
			space.left,
			space.top,
			width,
			height + list,
			SWP_NOACTIVATE,
		)
		.expect("owned combo box accepts layout");
		let item = |index: isize, height: i32| {
			SendMessageW(
				control,
				CB_SETITEMHEIGHT,
				Some(WPARAM(index as usize)),
				Some(LPARAM(height.max(1) as isize)),
			)
		};
		item(0, line);
		item(-1, height);
		let mut closed = RECT::default();
		let _ = GetWindowRect(control, &raw mut closed);
		item(-1, height - (closed.bottom - closed.top - height));
	}
}

/// The window of the open list.
fn list_window(control: HWND) -> Option<HWND> {
	let mut info = COMBOBOXINFO {
		cbSize: size_of::<COMBOBOXINFO>() as u32,
		..Default::default()
	};
	// SAFETY: The buffer states its size.
	unsafe { GetComboBoxInfo(control, &raw mut info) }.ok()?;

	(!info.hwndList.is_invalid()).then_some(info.hwndList)
}

fn line_height(widget: &Widget) -> i32 {
	widget.font.borrow().line_height() + 2 * pixels(widget, PADDING[1])
}

fn pixels(widget: &Widget, points: f32) -> i32 {
	(points * widget.scale()).round() as i32
}

/// Whether the app draws the closed control, instead of Windows.
fn is_custom(widget: &Widget) -> bool {
	widget.props.borrow().is_custom_drawn()
}

/// The colors of the text and of what is behind it: the app's for a control it
/// draws itself, and the ones of Windows for the others.
fn colors(widget: &Widget) -> [Color; 2] {
	if is_custom(widget) {
		[widget.foreground(), widget.background()]
	} else {
		let color = widget.props.borrow().color;
		[
			color.unwrap_or_else(|| system(COLOR_WINDOWTEXT)),
			system(COLOR_WINDOW),
		]
	}
}

fn system(index: SYS_COLOR_INDEX) -> Color {
	// SAFETY: The query takes a number.
	let [red, green, blue, _] = unsafe { GetSysColor(index) }.to_le_bytes();
	Color::rgba(red, green, blue, 255)
}

/// Draws one line of the open list, or the chosen one in a combo box that
/// Windows draws.
pub(crate) fn draw_line(widget: &Widget, draw: &DRAWITEMSTRUCT) {
	let Some(lines) = &widget.lines else {
		return;
	};
	let has = |state: ODS_FLAGS| draw.itemState.0 & state.0 != 0;
	let closed = has(ODS_COMBOBOXEDIT);

	if closed && is_custom(widget) {
		// SAFETY: The combo box is live. Painting all of it is one message.
		unsafe {
			let _ = InvalidateRect(Some(draw.hwndItem), None, false);
		}

		return;
	}

	let [text, behind] = colors(widget);
	let rows = lines.rows.borrow();
	let row = rows.get(draw.itemID as usize);
	let can_choose = row.is_some_and(|row| row.proposes().is_some());
	let selected = has(ODS_SELECTED) && (can_choose || closed);
	let [text, behind] = match row {
		_ if selected => [system(COLOR_HIGHLIGHTTEXT), system(COLOR_HIGHLIGHT)],
		Some(SelectRow::Heading(_)) => [text, behind],
		_ if can_choose && widget.interactive() => [text, behind],
		_ => [faded(text, behind), behind],
	};
	let mut space = draw.rcItem;

	// SAFETY: Windows lends the DC for this synchronous call, and gets back the
	// font it had.
	unsafe {
		FillRect(draw.hDC, &raw const space, Brush::new(behind).0);
		let padding = if closed {
			2
		} else {
			pixels(widget, PADDING[0])
		};
		space.left += padding;
		space.right -= padding;

		if let Some(row) = row {
			let heading = matches!(row, SelectRow::Heading(_))
				.then(|| Font::new(heading_style(&widget.props.borrow()), widget.scale()));
			let font = heading
				.as_ref()
				.map_or_else(|| widget.font.borrow().0, |font| font.0);
			let previous = SelectObject(draw.hDC, font.into());
			draw_label(draw.hDC, row.label(), space, text);
			SelectObject(draw.hDC, previous);
		}

		if closed && has(ODS_FOCUS) {
			let _ = DrawFocusRect(draw.hDC, &raw const draw.rcItem);
		}
	}
}

/// How a group's heading is written: in bold, with the family's own bold face
/// when the app declares one.
fn heading_style(props: &NativeProps) -> TextStyle {
	let mut style = props.text_style();
	style.font_weight = FontWeight::Bold;
	style.face = props.font_face(FontWeight::Bold.value(), style.italic);
	style
}

fn draw_label(dc: HDC, label: &str, mut space: RECT, color: Color) {
	// SAFETY: The caller lends the DC for this synchronous call. It is mirrored
	// on a page that runs from right to left, so the left is where lines start.
	unsafe {
		SetTextColor(dc, rgb(color));
		SetBkMode(dc, TRANSPARENT);
	}
	draw_text(
		dc,
		label,
		&mut space,
		DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS,
	);
}

/// Draws the closed control in the app's own colors, and says whether it did.
pub(crate) fn paint(widget: &Widget, control: HWND) -> bool {
	let Some(lines) = widget.lines.as_ref().filter(|_| is_custom(widget)) else {
		return false;
	};
	let props = widget.props.borrow();
	let scale = widget.scale();
	let border = props.border_width.unwrap_or(0.0);
	let [start, end] = props.content_insets.map_or([PADDING[0]; 2], |insets| {
		if props.is_rtl() {
			[insets.right - border, insets.left - border]
		} else {
			[insets.left - border, insets.right - border]
		}
	});
	let rows = lines.rows.borrow();
	let row = current(control).and_then(|line| rows.get(line));
	let [text, behind] = colors(widget);
	let color = if matches!(row, Some(SelectRow::Option { .. })) && widget.interactive() {
		text
	} else {
		faded(text, behind)
	};
	let mut paint = PAINTSTRUCT::default();
	let mut space = RECT::default();

	// SAFETY: Begin/EndPaint bracket all use of this DC, which gets back the
	// font and the pen it had.
	unsafe {
		let dc = BeginPaint(control, &raw mut paint);
		let _ = GetClientRect(control, &raw mut space);
		FillRect(dc, &raw const space, widget.brush.borrow().0);
		let font = SelectObject(dc, widget.font.borrow().0.into());
		let [half, width] = [(4.0 * scale).round() as i32, (1.5 * scale).round() as i32];
		let arrow = space.right - (end * scale).round() as i32 - half;
		let middle = i32::midpoint(space.top, space.bottom);
		let pen = CreatePen(PS_SOLID, width.max(1), rgb(text));
		let previous = SelectObject(dc, pen.into());
		let _ = Polyline(
			dc,
			&[
				POINT {
					x: arrow - half,
					y: middle - half / 2,
				},
				POINT {
					x: arrow,
					y: middle + half / 2,
				},
				POINT {
					x: arrow + half + 1,
					y: middle - half / 2 - 1,
				},
			],
		);
		SelectObject(dc, previous);
		let _ = DeleteObject(pen.into());

		if let Some(row) = row {
			let label = RECT {
				left: space.left + (start * scale).round() as i32,
				right: arrow - 2 * half,
				..space
			};
			draw_label(dc, row.label(), label, color);
		}
		SelectObject(dc, font);

		if windows::Win32::UI::Input::KeyboardAndMouse::GetFocus() == control {
			let _ = InflateRect(&raw mut space, -2, -2);
			SetTextColor(dc, rgb(text));
			SetBkColor(dc, rgb(behind));
			let _ = DrawFocusRect(dc, &raw const space);
		}
		let _ = EndPaint(control, &raw const paint);
	}

	true
}

#[cfg(test)]
mod tests {
	use std::path::Path;

	use leptoskit_native::FontFamily;
	use leptoskit_native::NativeProps;
	use leptoskit_native::RareProps;
	use leptoskit_native::SelectOption;
	use leptoskit_native::components::Select;
	use leptoskit_native::fonts::DeclaredFamily;
	use leptoskit_native::fonts::FontFace;
	use leptoskit_native::fonts::Fonts;

	use super::choosable;
	use super::heading_style;

	#[test]
	fn a_heading_is_in_the_bold_face_of_its_family() {
		let face = |file: &str, weight: u16| FontFace {
			file: file.to_owned(),
			weight: [weight; 2],
			italic: false,
		};
		let fonts = Fonts {
			families: vec![DeclaredFamily {
				name: "display".to_owned(),
				family: "display".to_owned(),
				faces: vec![face("regular.ttf", 400), face("bold.ttf", 700)],
			}],
		};
		leptoskit_native::fonts::install(fonts, Path::new("assets")).expect("one set of fonts");
		let props = NativeProps {
			rare: RareProps {
				font_family: Some(FontFamily::Declared(0)),
				..RareProps::default()
			}
			.into(),
			..NativeProps::default()
		};
		let file = |style: leptoskit_native::TextStyle| style.face.map(|face| face.index);

		assert_eq!(file(props.text_style()), Some(0));
		assert_eq!(file(heading_style(&props)), Some(1));
	}

	#[test]
	fn the_arrow_keys_pass_over_lines_that_cannot_be_chosen() {
		let (rows, _) = Select()
			.placeholder("Pick a country")
			.option_item(SelectOption::new("no", "Norway").group("Europe"))
			.option_item(SelectOption::new("ng", "Nigeria").group("Africa"))
			.option_item(SelectOption::new("aq", "Antarctica").disabled(true))
			.props
			.select_rows();

		// The placeholder, Europe, Norway, Africa, Nigeria, Antarctica.
		assert_eq!(choosable(&rows, 1, false), Some(2));
		assert_eq!(choosable(&rows, 3, false), Some(4));
		assert_eq!(choosable(&rows, 3, true), Some(2));
		assert_eq!(choosable(&rows, 5, false), Some(4), "the last one stays");
		assert_eq!(choosable(&rows, 0, true), Some(2), "the first one stays");
		assert_eq!(choosable(&rows, 4, true), Some(4));
		assert_eq!(choosable(&[], 0, false), None);
	}
}
