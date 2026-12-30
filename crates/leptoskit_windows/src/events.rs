//! Retained subclass callbacks, controlled proposals, and primitive painting.

use std::cell::Cell;
use std::cell::RefCell;
use std::rc::Rc;
use std::rc::Weak;

use leptoskit_native::Color;
use leptoskit_native::NativeEvent;
use leptoskit_native::NativeKind;
use leptoskit_yoga::NodeId;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::Accessibility::IRawElementProviderSimple;
use windows::Win32::UI::Accessibility::UiaReturnRawElementProvider;
use windows::Win32::UI::Accessibility::UiaRootObjectId;
use windows::Win32::UI::Controls::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::DefSubclassProc;
use windows::Win32::UI::Shell::GetWindowSubclass;
use windows::Win32::UI::Shell::RemoveWindowSubclass;
use windows::Win32::UI::Shell::SetWindowSubclass;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::accessibility::DecorativeProvider;
use crate::accessibility::ElementProvider;
use crate::accessibility::SliderProvider;
use crate::backend::SLIDER_TICKS;
use crate::backend::Widget;
use crate::backend::window_text;
use crate::drawing::Brush;
use crate::drawing::draw_text;
use crate::drawing::faded;
use crate::drawing::rgb;
use crate::drawing::text_flags;
use crate::keys::KeyListener;

/// A UI-thread callback receiving a native user proposal.
pub type EventListener = Rc<dyn Fn(NodeId, NativeEvent)>;

/// Tells a control's listener that focus moved while a batch was applied. The
/// `WPARAM` is 1 for a control that took focus and 0 for one that lost it.
const LATE_FOCUS: u32 = WM_APP + 1;

fn focus_event(focused: bool) -> NativeEvent {
	if focused {
		NativeEvent::Focus
	} else {
		NativeEvent::Blur
	}
}

#[derive(Default)]
pub(crate) struct EventSink {
	pub listener: RefCell<Option<EventListener>>,
	pub keys: RefCell<Option<KeyListener>>,
	suppressed: Cell<usize>,
	active_callbacks: Cell<usize>,
	/// The widgets under the pointer that track it, innermost first.
	pub pointed: RefCell<Vec<Weak<Widget>>>,
}

pub(crate) struct Suppression(Rc<EventSink>);

pub(crate) struct ActiveSinkCallback(Rc<EventSink>);

impl Drop for ActiveSinkCallback {
	fn drop(&mut self) {
		self.0
			.active_callbacks
			.set(self.0.active_callbacks.get().saturating_sub(1));
	}
}

impl EventSink {
	pub fn suppress(self: &Rc<Self>) -> Suppression {
		self.suppressed.set(self.suppressed.get() + 1);
		Suppression(Rc::clone(self))
	}

	pub fn enter_callback(self: &Rc<Self>) -> ActiveSinkCallback {
		self.active_callbacks.set(self.active_callbacks.get() + 1);
		ActiveSinkCallback(Rc::clone(self))
	}

	pub fn has_active_callbacks(&self) -> bool {
		self.active_callbacks.get() != 0
	}

	/// Whether a batch is being applied, which no listener hears events in.
	pub fn is_suppressed(&self) -> bool {
		self.suppressed.get() != 0
	}

	/// What hears a key now, if anything does.
	pub fn key_listener(&self) -> Option<KeyListener> {
		(self.suppressed.get() == 0)
			.then(|| self.keys.borrow().clone())
			.flatten()
	}

	pub fn emit(self: &Rc<Self>, widget: &Widget, event: NativeEvent) {
		if self.suppressed.get() != 0 || !widget.interactive() {
			return;
		}

		let listener = self.listener.borrow().clone();

		if let Some(listener) = listener {
			let _guard = self.enter_callback();
			listener(widget.id, event);
		}
	}
}

impl Drop for Suppression {
	fn drop(&mut self) {
		self.0.suppressed.set(self.0.suppressed.get() - 1);
	}
}

struct Context {
	widget: Weak<Widget>,
	control: bool,
}

pub(crate) fn install_subclass(widget: &Rc<Widget>, hwnd: HWND, control: bool) {
	let context = Rc::new(Context {
		widget: Rc::downgrade(widget),
		control,
	});
	let retained = Rc::into_raw(context);
	// SAFETY: The subclass owns this one Rc until WM_NCDESTROY. Callbacks take
	// another Rc before dispatch, so reentrant destruction cannot free it
	// early.
	if !unsafe { SetWindowSubclass(hwnd, Some(subclass), 1, retained as usize) }.as_bool() {
		// SAFETY: Installation failed, so no callback owns the transferred Rc.
		unsafe {
			drop(Rc::from_raw(retained));
		}
		panic!("Windows could not install a native widget subclass");
	}
}

/// The live widget whose windows `window` is, or is inside.
pub(crate) fn widget_around(mut window: HWND) -> Option<Rc<Widget>> {
	while !window.is_invalid() {
		let mut data = 0;
		// SAFETY: The query accepts any window handle and fills one local
		// number, the context `install_subclass` gave this window. The
		// subclass owns that context for as long as the window has it.
		let context = unsafe {
			GetWindowSubclass(window, Some(subclass), 1, Some(&raw mut data))
				.as_bool()
				.then(|| &*(data as *const Context))
		};

		if let Some(context) = context {
			return context.widget.upgrade().filter(|widget| widget.alive.get());
		}

		// SAFETY: The query accepts any window handle.
		window = unsafe { GetAncestor(window, GA_PARENT) };
	}

	None
}

unsafe extern "system" fn subclass(
	hwnd: HWND,
	message: u32,
	wparam: WPARAM,
	lparam: LPARAM,
	_id: usize,
	data: usize,
) -> LRESULT {
	let pointer = data as *const Context;
	// SAFETY: SetWindowSubclass installed an Rc pointer. Keep an extra
	// reference across callbacks, which may synchronously destroy this
	// exact HWND.
	let context = unsafe {
		Rc::increment_strong_count(pointer);
		Rc::from_raw(pointer)
	};

	if message == WM_NCDESTROY {
		if let Some(widget) = context.widget.upgrade() {
			widget.alive.set(false);
			widget.animating.set(false);

			if hwnd == widget.frame {
				widget.frame_alive.set(false);
			}

			if hwnd == widget.composition {
				widget.composition_alive.set(false);
			}

			if Some(hwnd) == widget.control {
				widget.control_alive.set(false);

				if let Some(text_view) = widget.text_view.take() {
					text_view.retire_on_destroy();
				}
			}

			if Some(hwnd) == widget.document {
				widget.document_alive.set(false);
			}
		}

		// SAFETY: This is the subclass's final message; release its installed
		// Rc exactly once, while the local reference keeps the context
		// alive.
		unsafe {
			let _ = RemoveWindowSubclass(hwnd, Some(subclass), 1);
			drop(Rc::from_raw(pointer));

			return DefSubclassProc(hwnd, message, wparam, lparam);
		}
	}

	let Some(widget) = context.widget.upgrade() else {
		// SAFETY: Forwarding untouched arguments to the next native procedure.
		return unsafe { DefSubclassProc(hwnd, message, wparam, lparam) };
	};

	if !widget.alive.get() {
		// SAFETY: Destruction messages continue through the original procedure.
		return unsafe { DefSubclassProc(hwnd, message, wparam, lparam) };
	}

	if message == WM_NCHITTEST && widget.decorative() {
		return LRESULT(HTTRANSPARENT as isize);
	}

	if let Some(result) = crate::pointer::message(&widget, hwnd, message, lparam) {
		return result;
	}

	if message == WM_GETOBJECT
		&& lparam.0 as i32 == UiaRootObjectId
		&& (widget.presentational() || hwnd != widget.element_window())
	{
		let provider: IRawElementProviderSimple = DecorativeProvider {
			widget: Rc::downgrade(&widget),
			hwnd,
		}
		.into();
		// SAFETY: UI Automation retains the COM provider for as long as needed;
		// the provider holds only a weak widget and rejects calls after
		// teardown.
		return unsafe { UiaReturnRawElementProvider(hwnd, wparam, lparam, &provider) };
	}

	if message == WM_GETOBJECT
		&& lparam.0 as i32 == UiaRootObjectId
		&& crate::accessibility::speaks_for(&widget, hwnd)
	{
		let provider: IRawElementProviderSimple = ElementProvider {
			widget: Rc::downgrade(&widget),
			hwnd,
		}
		.into();
		// SAFETY: As above; UIA retains the provider, which holds the widget
		// weakly.
		return unsafe { UiaReturnRawElementProvider(hwnd, wparam, lparam, &provider) };
	}

	if message == WM_GETOBJECT
		&& lparam.0 as i32 == UiaRootObjectId
		&& context.control
		&& widget.kind == NativeKind::Slider
	{
		let provider: IRawElementProviderSimple = SliderProvider {
			widget: Rc::downgrade(&widget),
			hwnd,
		}
		.into();
		// SAFETY: UIA retains the provider; proposals use the shared f64 state,
		// never the trackbar's internal normalized integer coordinate range.
		return unsafe { UiaReturnRawElementProvider(hwnd, wparam, lparam, &provider) };
	}

	if hwnd == widget.composition {
		if message == WM_PAINT {
			let mut paint = PAINTSTRUCT::default();
			// SAFETY: Group pixels are covered by the union of its frame, child
			// groups, and a drawing's ink. Validate without adding an opaque
			// composition backdrop; only ink past a drawing's frame paints
			// here, since the frame clips its own pixels out of the group.
			unsafe {
				let dc = BeginPaint(hwnd, &raw mut paint);

				if widget.kind == NativeKind::Vector {
					paint_overflow(&widget, dc, &paint.rcPaint);
				}

				let _ = EndPaint(hwnd, &raw const paint);
			}

			return LRESULT(0);
		}

		// A drawing's frame stays its hit target, as on the web: ink painted
		// past the frame lets input through to whatever lies beneath.
		if message == WM_NCHITTEST && widget.kind == NativeKind::Vector {
			let point = POINT {
				x: i32::from((lparam.0 & 0xffff) as u16 as i16),
				y: i32::from(((lparam.0 >> 16) & 0xffff) as u16 as i16),
			};
			let mut frame = RECT::default();
			// SAFETY: The frame is a live window owned by this widget.
			let inside = unsafe {
				GetWindowRect(widget.frame, &raw mut frame).is_ok()
					&& PtInRect(&raw const frame, point).as_bool()
			};

			if !inside {
				return LRESULT(HTTRANSPARENT as isize);
			}
		}

		// SAFETY: Actual widget input/paint belongs to the Yoga-sized frame.
		return unsafe { DefSubclassProc(hwnd, message, wparam, lparam) };
	}

	if context.control {
		if let Some(result) = text_view_control_message(&widget, hwnd, message, wparam, lparam) {
			return result;
		}

		if let Some(result) = control_message(&widget, hwnd, message, wparam, lparam) {
			return result;
		}
	} else if let Some(result) = frame_message(&widget, hwnd, message, wparam, lparam) {
		return result;
	}

	// SAFETY: No borrowed widget state crosses the native default procedure.
	unsafe { DefSubclassProc(hwnd, message, wparam, lparam) }
}

/// Which keys a control keeps from the window around it, given what Windows
/// says about the key in `wparam`.
fn wanted_keys(kind: NativeKind, wparam: WPARAM, wanted: isize) -> isize {
	let key = |key: VIRTUAL_KEY| wparam.0 == usize::from(key.0);
	let mut wanted = wanted | (DLGC_WANTARROWS | DLGC_WANTCHARS) as isize;

	// A text area asks for every key and gives Tab and Escape to the window
	// around it, as in a dialog. That is our frame, where Tab would go no
	// further and Escape would close it.
	if kind.is_text_field() && (key(VK_TAB) || key(VK_ESCAPE)) {
		wanted &= !((DLGC_WANTALLKEYS | DLGC_WANTTAB) as isize);
	}

	if key(VK_RETURN)
		&& (kind.is_text_field() || matches!(kind, NativeKind::Button | NativeKind::Pressable))
	{
		wanted |= DLGC_WANTMESSAGE as isize;
	}

	wanted
}

fn text_view_control_message(
	widget: &Widget,
	hwnd: HWND,
	message: u32,
	wparam: WPARAM,
	lparam: LPARAM,
) -> Option<LRESULT> {
	let text_view = widget.text_view.borrow().clone()?;

	if message == WM_GETDLGCODE {
		// SAFETY: Querying native keyboard preferences with the original
		// message.
		let wanted = unsafe { DefSubclassProc(hwnd, message, wparam, lparam) };
		let wanted = wanted_keys(widget.kind, wparam, wanted.0);
		return Some(LRESULT(crate::text_view::wanted_keys(
			&text_view, wparam, wanted,
		)));
	}

	crate::text_view::control_message(&text_view, hwnd, message, wparam, lparam)
}

fn control_message(
	widget: &Rc<Widget>,
	hwnd: HWND,
	message: u32,
	wparam: WPARAM,
	lparam: LPARAM,
) -> Option<LRESULT> {
	// BUTTON sends itself BM_SETSTATE whenever its pushed state changes: on
	// pointer press, when a held pointer leaves or returns, on Space, and on
	// release, cancellation, or lost focus.
	if message == BM_SETSTATE && matches!(widget.kind, NativeKind::Button | NativeKind::Pressable) {
		// SAFETY: Native painting of the new state completes before the
		// callback, which may restyle this control. No HWND is accessed
		// after the listener runs.
		let result = unsafe { DefSubclassProc(hwnd, message, wparam, lparam) };
		let pushed = wparam.0 != 0;

		if widget.pushed.replace(pushed) != pushed {
			widget.sink.emit(
				widget,
				if pushed {
					NativeEvent::PressIn
				} else {
					NativeEvent::PressOut
				},
			);
		}

		return Some(result);
	}

	if message == WM_PAINT && widget.kind == NativeKind::TextArea {
		// SAFETY: The control paints itself first, with the original message.
		let result = unsafe { DefSubclassProc(hwnd, message, wparam, lparam) };
		paint_hint(widget, hwnd);

		return Some(result);
	}

	if widget.kind == NativeKind::Select
		&& let Some(result) = select_message(widget, hwnd, message, wparam, lparam)
	{
		return Some(result);
	}

	if matches!(message, WM_SETFOCUS | WM_KILLFOCUS) {
		// SAFETY: Complete native focus processing before the callback can
		// remove the control. No HWND is accessed after the listener
		// runs.
		let result = unsafe { DefSubclassProc(hwnd, message, wparam, lparam) };
		let focused = message == WM_SETFOCUS;

		if widget.sink.is_suppressed() {
			// A batch moved focus itself, and no listener runs inside one.
			// SAFETY: The control is alive, and takes the message once the
			// batch is done.
			let _ = unsafe {
				PostMessageW(
					Some(hwnd),
					LATE_FOCUS,
					WPARAM(usize::from(focused)),
					LPARAM(0),
				)
			};
		} else {
			widget.sink.emit(widget, focus_event(focused));

			// A control that is pressed stays under the pointer, and one that
			// has focus again with its window stays where the person left it.
			// SAFETY: The query has no arguments that can be invalid.
			if focused && wparam.0 != 0 && unsafe { GetKeyState(i32::from(VK_LBUTTON.0)) } >= 0 {
				reveal(widget);
			}
		}

		return Some(result);
	}

	if message == LATE_FOCUS {
		let focused = wparam.0 != 0;

		// SAFETY: The query has no arguments.
		if (unsafe { GetFocus() } == hwnd) == focused {
			widget.sink.emit(widget, focus_event(focused));

			if focused {
				reveal(widget);
			}
		}

		return Some(LRESULT(0));
	}

	if message == WM_GETDLGCODE {
		// SAFETY: Querying native keyboard preferences with the original
		// message.
		let wanted = unsafe { DefSubclassProc(hwnd, message, wparam, lparam) };
		return Some(LRESULT(wanted_keys(widget.kind, wparam, wanted.0)));
	}

	if message != WM_KEYDOWN {
		return None;
	}

	let key = wparam.0 as u16;

	if matches!(widget.kind, NativeKind::Button | NativeKind::Pressable) && key == VK_RETURN.0 {
		if lparam.0 & (1 << 30) == 0 {
			propose(widget, NativeEvent::Press);
		}

		return Some(LRESULT(0));
	}

	if matches!(
		widget.kind,
		NativeKind::TextInput | NativeKind::PasswordInput | NativeKind::NumberInput
	) && key == VK_RETURN.0
	{
		propose(
			widget,
			NativeEvent::Submit {
				value: window_text(hwnd),
			},
		);

		return Some(LRESULT(0));
	}

	if widget.kind == NativeKind::Radio
		&& [VK_LEFT.0, VK_RIGHT.0, VK_UP.0, VK_DOWN.0].contains(&key)
	{
		let (backward, _) = sideways_keys(widget);
		radio_arrow(widget, key == backward || key == VK_UP.0);

		return Some(LRESULT(0));
	}

	if widget.kind != NativeKind::Slider {
		return None;
	}

	let state = widget.props.borrow().slider.unwrap_or_default();
	let increment = state.step().unwrap_or((state.max() - state.min()) / 100.0);
	let (backward, forward) = sideways_keys(widget);

	let next = match key {
		key if key == VK_HOME.0 => state.min(),

		key if key == VK_END.0 => state.max(),

		key if key == backward || key == VK_DOWN.0 => (-increment).mul_add(1.0, state.value()),

		key if key == forward || key == VK_UP.0 => increment.mul_add(1.0, state.value()),

		key if key == VK_PRIOR.0 => increment.mul_add(10.0, state.value()),

		key if key == VK_NEXT.0 => (-increment).mul_add(10.0, state.value()),
		_ => return None,
	};

	if let Some(value) = state.proposed_value(next) {
		propose(widget, NativeEvent::ValueChange { value });
	}

	Some(LRESULT(0))
}

pub(crate) fn propose(widget: &Rc<Widget>, event: NativeEvent) {
	widget.sink.emit(widget, event);
	widget.restore_control();
}

/// What a drop-down list does differently from the combo box of Windows.
fn select_message(
	widget: &Rc<Widget>,
	control: HWND,
	message: u32,
	wparam: WPARAM,
	lparam: LPARAM,
) -> Option<LRESULT> {
	match message {
		crate::select::SETTLE => crate::select::settle(widget, control),
		WM_SETFOCUS | WM_KILLFOCUS => {
			// Windows draws only the text anew, and the arrow shows focus too.
			// SAFETY: The control is live and belongs to this widget.
			unsafe {
				let _ = InvalidateRect(Some(control), None, false);
			}

			return None;
		}
		WM_PAINT if crate::select::paint(widget, control) => {}
		// Turning the wheel scrolls the page and leaves the choice alone.
		WM_MOUSEWHEEL if !crate::select::is_open(control) => {
			// SAFETY: The frame is live, and its default procedure hands the
			// message on to what is around it.
			return Some(unsafe {
				SendMessageW(widget.frame, message, Some(wparam), Some(lparam))
			});
		}
		_ => return None,
	}

	Some(LRESULT(0))
}

/// The arrow keys that point to where a line starts and to where it ends.
fn sideways_keys(widget: &Widget) -> (u16, u16) {
	if widget.props.borrow().is_rtl() {
		(VK_RIGHT.0, VK_LEFT.0)
	} else {
		(VK_LEFT.0, VK_RIGHT.0)
	}
}

fn radio_arrow(widget: &Rc<Widget>, backward: bool) {
	if !widget.interactive() {
		return;
	}

	let group = widget.props.borrow().radio_group.clone();
	let mut root = Rc::clone(widget);

	loop {
		let parent = root.parent.borrow().upgrade();
		let Some(parent) = parent else { break };
		root = parent;
	}

	fn collect(
		widget: &Rc<Widget>,
		group: Option<&leptoskit_native::RadioGroup>,
		members: &mut Vec<Rc<Widget>>,
	) {
		if widget.kind == NativeKind::Radio
			&& widget.props.borrow().radio_group.as_ref() == group
			&& widget.interactive()
		{
			members.push(Rc::clone(widget));
		}

		for child in widget.children.borrow().iter() {
			collect(child, group, members);
		}
	}

	let mut members = Vec::new();
	collect(&root, group.as_ref(), &mut members);
	let Some(index) = members.iter().position(|member| member.id == widget.id) else {
		return;
	};
	let next = if backward {
		(index + members.len() - 1) % members.len()
	} else {
		(index + 1) % members.len()
	};

	let target = Rc::clone(&members[next]);

	if let Some(control) = target.control {
		// SAFETY: The member remains retained during focus callbacks. Those may
		// remove it, which propose's live-state check handles before any
		// access.
		unsafe {
			let _ = SetFocus(Some(control));
		}
	}

	propose(&target, NativeEvent::Toggle { checked: true });
}

fn control_command_event(widget: &Widget, control: HWND, notification: u32) -> Option<NativeEvent> {
	match (widget.kind, notification) {
		(NativeKind::Button | NativeKind::Pressable, BN_CLICKED) => Some(NativeEvent::Press),
		(NativeKind::Switch | NativeKind::Checkbox, BN_CLICKED) => Some(NativeEvent::Toggle {
			checked: !widget.props.borrow().checked.unwrap_or(false),
		}),
		(NativeKind::Radio, BN_CLICKED) => Some(NativeEvent::Toggle { checked: true }),
		(kind, EN_CHANGE) if kind.is_text_field() && widget.text_view.borrow().is_none() => {
			Some(NativeEvent::Change {
				value: crate::backend::edit_text(widget.kind, control),
			})
		}
		_ => None,
	}
}

fn frame_message(
	widget: &Rc<Widget>,
	hwnd: HWND,
	message: u32,
	wparam: WPARAM,
	lparam: LPARAM,
) -> Option<LRESULT> {
	match message {
		WM_NOTIFY if lparam.0 != 0 => {
			// SAFETY: WM_NOTIFY carries an NMHDR with a lifetime spanning this
			// synchronous call; NM_CUSTOMDRAW extends it with NMCUSTOMDRAW.
			let header = unsafe { &*(lparam.0 as *const NMHDR) };

			if widget.control == Some(header.hwndFrom)
				&& header.code == NM_CUSTOMDRAW
				&& matches!(
					widget.kind,
					NativeKind::Button
						| NativeKind::Pressable
						| NativeKind::Switch
						| NativeKind::Checkbox
						| NativeKind::Radio
				) {
				// SAFETY: The notification code establishes the concrete
				// payload.
				let draw = unsafe { &*(lparam.0 as *const NMCUSTOMDRAW) };

				if draw.dwDrawStage == CDDS_PREPAINT {
					let native_button = widget.kind == NativeKind::Button && {
						let props = widget.props.borrow();
						props.background.is_none()
							&& props.color.is_none()
							&& props.border_width.is_none()
							&& props.corner_radius.is_none()
					};

					if native_button {
						return None;
					}

					paint_button(widget, draw);

					return Some(LRESULT(CDRF_SKIPDEFAULT as isize));
				}
			}

			None
		}

		WM_COMMAND
			if widget
				.control
				.is_some_and(|control| control.0 as isize == lparam.0) =>
		{
			let notification = ((wparam.0 >> 16) & 0xffff) as u32;
			let control = widget.control.expect("matched control");

			match (widget.kind, notification) {
				(NativeKind::Select, _) => crate::select::command(widget, control, notification),
				(NativeKind::ColorPicker, BN_CLICKED) => crate::color::choose(widget, control),
				_ => {}
			}

			// The control draws only the lines that changed, and a longer
			// placeholder was on others too.
			if notification == EN_CHANGE && widget.hinted.get() {
				// SAFETY: The control is live and belongs to this widget.
				unsafe {
					let _ = InvalidateRect(Some(control), None, true);
				}
			}

			let event = control_command_event(widget, control, notification);

			if let Some(event) = event {
				propose(widget, event);
			}

			Some(LRESULT(0))
		}

		WM_HSCROLL if widget.kind == NativeKind::Slider && lparam.0 != 0 => {
			let state = widget.props.borrow().slider.unwrap_or_default();
			// SAFETY: This is a normalized integer coordinate, never the shared
			// f64 value. Snapping always goes through SliderState.
			let coordinate = unsafe {
				SendMessageW(widget.control.expect("slider control"), WM_USER, None, None).0
			};
			let fraction = coordinate as f64 / f64::from(SLIDER_TICKS);
			let proposal = fraction.mul_add(state.max() - state.min(), state.min());

			if let Some(value) = state.proposed_value(proposal) {
				propose(widget, NativeEvent::ValueChange { value });
			}

			Some(LRESULT(0))
		}

		WM_VSCROLL | WM_HSCROLL | WM_MOUSEWHEEL | WM_MOUSEHWHEEL if widget.document.is_some() => {
			scroll(widget, message, wparam);
			Some(LRESULT(0))
		}

		WM_TIMER if wparam.0 == 1 => {
			widget.phase.set(widget.phase.get().wrapping_add(1));

			if widget.kind == NativeKind::LinearProgressIndicator && widget.animating.get() {
				// SAFETY: The native progress control is advanced by our one
				// owned timer so hiding or deletion stops all
				// animation work.
				unsafe {
					SendMessageW(
						widget.control.expect("progress control"),
						PBM_SETPOS,
						Some(WPARAM((widget.phase.get() as usize * 300) % 10_000)),
						None,
					);
				}
			}

			// SAFETY: Invalidation schedules painting without borrowed state.
			unsafe {
				let _ = InvalidateRect(Some(hwnd), None, false);
			}

			if widget.kind == NativeKind::ActivityIndicator {
				crate::behind::repaint_labels_over(widget);
			}

			Some(LRESULT(0))
		}

		// The space around a field's text belongs to the field.
		WM_LBUTTONDOWN if widget.kind.is_text_field() && widget.interactive() => {
			let control = widget.control?;
			// SAFETY: The edit control is live and belongs to this thread. The
			// focus callbacks run without any borrowed widget state.
			unsafe {
				let _ = SetFocus(Some(control));
			}
			Some(LRESULT(0))
		}
		WM_DRAWITEM if lparam.0 != 0 => {
			// SAFETY: The message carries a DRAWITEMSTRUCT that lives as long as
			// this synchronous call.
			let draw = unsafe { &*(lparam.0 as *const DRAWITEMSTRUCT) };

			match widget.kind {
				NativeKind::Select => crate::select::draw_line(widget, draw),
				NativeKind::ColorPicker => crate::color::draw(widget, draw),
				_ => return None,
			}

			Some(LRESULT(1))
		}
		WM_ERASEBKGND => Some(LRESULT(1)),
		WM_PAINT => {
			paint(widget, hwnd);
			Some(LRESULT(0))
		}
		WM_CTLCOLORSTATIC | WM_CTLCOLOREDIT | WM_CTLCOLORBTN | WM_CTLCOLORLISTBOX => {
			let dc = HDC(wparam.0 as *mut _);

			// The label draws its text on the picture this brush fills it with.
			if let Some(control) = widget.control
				&& let Some(behind) = crate::behind::brush(widget, control, dc)
			{
				// SAFETY: As below; the widget keeps the brush until the next
				// query.
				unsafe {
					SetTextColor(dc, rgb(widget.foreground()));
					SetBkMode(dc, TRANSPARENT);
				}
				let filled = behind.0;
				widget.behind.replace(Some(behind));

				return Some(LRESULT(filled.0 as isize));
			}

			let foreground = widget.foreground();
			let background = widget.background();
			// SAFETY: Windows supplied this DC for the synchronous color query.
			unsafe {
				SetTextColor(dc, rgb(foreground));
				SetBkColor(dc, rgb(background));
			}
			Some(LRESULT(widget.brush.borrow().0.0 as isize))
		}
		_ => None,
	}
}

fn scroll(widget: &Rc<Widget>, message: u32, wparam: WPARAM) {
	if !widget.interactive() {
		return;
	}

	let horizontal = message == WM_HSCROLL || message == WM_MOUSEHWHEEL;
	let axis = usize::from(!horizontal);
	let mut offset = widget.scroll.get();
	let client = widget.viewport();
	let viewport = if horizontal {
		client.right - client.left
	} else {
		client.bottom - client.top
	};

	let maximum = (widget.extent.get()[axis] - viewport).max(0);

	if matches!(message, WM_MOUSEWHEEL | WM_MOUSEHWHEEL) {
		let delta = ((wparam.0 >> 16) as u16) as i16;
		offset[axis] += if horizontal {
			i32::from(delta)
		} else {
			-i32::from(delta)
		} * 48 / 120;
	} else {
		let command = (wparam.0 & 0xffff) as u32;

		offset[axis] = match command {
			value if value == SB_LINEUP.0 as u32 => offset[axis] - 20,

			value if value == SB_LINEDOWN.0 as u32 => offset[axis] + 20,

			value if value == SB_PAGEUP.0 as u32 => offset[axis] - viewport,

			value if value == SB_PAGEDOWN.0 as u32 => offset[axis] + viewport,

			value if value == SB_TOP.0 as u32 => 0,

			value if value == SB_BOTTOM.0 as u32 => maximum,

			value if value == SB_THUMBTRACK.0 as u32 || value == SB_THUMBPOSITION.0 as u32 => {
				let mut info = SCROLLINFO {
					cbSize: size_of::<SCROLLINFO>() as u32,
					fMask: SIF_TRACKPOS,
					..Default::default()
				};
				// SAFETY: The output buffer matches SCROLLINFO's declared size.
				unsafe {
					GetScrollInfo(
						widget.frame,
						if horizontal { SB_HORZ } else { SB_VERT },
						&raw mut info,
					)
					.expect("owned scroll window has scroll information");
				}
				info.nTrackPos
			}
			_ => return,
		};
	}

	offset[axis] = offset[axis].clamp(0, maximum);
	scroll_to(widget, offset);
}

/// Scrolls the pages around a widget as little as it takes to show it.
fn reveal(widget: &Rc<Widget>) {
	let mut around = widget.parent.borrow().upgrade();

	while let Some(page) = around {
		// What a dialog or a popover holds is in no page behind it.
		if !widget.interactive() || page.shell.is_some() {
			return;
		}

		if page.document.is_some() {
			let view = page.viewport();
			let mut corners = [POINT::default(); 2];
			let mut bounds = RECT::default();

			// SAFETY: Both frames are live windows of this thread, and the
			// calls fill locals.
			unsafe {
				if GetWindowRect(widget.frame, &raw mut bounds).is_err() {
					return;
				}

				corners[0] = POINT {
					x: bounds.left,
					y: bounds.top,
				};
				corners[1] = POINT {
					x: bounds.right,
					y: bounds.bottom,
				};
				MapWindowPoints(None, Some(page.frame), &mut corners);
			}

			let [start, end] = corners;
			let offset = page.scroll.get();
			scroll_to(
				&page,
				[
					offset[0] + distance([start.x, end.x], [view.left, view.right]),
					offset[1] + distance([start.y, end.y], [view.top, view.bottom]),
				],
			);
		}

		around = page.parent.borrow().upgrade();
	}
}

/// How far to scroll for `item` to be in `view`. The start of an item that is
/// longer than the view matters most.
fn distance(item: [i32; 2], view: [i32; 2]) -> i32 {
	let [before, after] = [item[0] - view[0], item[1] - view[1]];

	if before < 0 {
		before
	} else {
		after.clamp(0, before)
	}
}

/// Moves a page, and tells the application if it did move.
fn scroll_to(widget: &Rc<Widget>, offset: [i32; 2]) {
	let previous = widget.scroll.replace(offset);
	widget.refresh_scroll();
	let offset = widget.scroll.get();

	if offset != previous {
		crate::behind::repaint_labels_over(widget);
		widget.sink.emit(
			widget,
			NativeEvent::Scroll {
				offset_x: offset[0] as f32 / widget.scale(),
				offset_y: offset[1] as f32 / widget.scale(),
			},
		);
	}
}

/// Draws the placeholder of an empty text area where its text would go.
/// Windows does this only for fields with one line.
fn paint_hint(widget: &Widget, control: HWND) {
	let props = widget.props.borrow();
	let hint = props.placeholder.as_deref().unwrap_or_default();
	// SAFETY: The control is live, and the DC is given back before returning.
	unsafe {
		let shown = !hint.is_empty() && GetWindowTextLengthW(control) == 0;
		widget.hinted.set(shown);

		if !shown {
			return;
		}

		let mut bounds = RECT::default();
		SendMessageW(
			control,
			EM_GETRECT,
			None,
			Some(LPARAM((&raw mut bounds) as isize)),
		);
		// The caret is drawn by inverting pixels, so it goes away meanwhile.
		let _ = HideCaret(Some(control));
		let dc = GetDC(Some(control));
		let previous = SelectObject(dc, widget.font.borrow().0.into());
		SetTextColor(dc, rgb(faded(widget.foreground(), widget.background())));
		SetBkMode(dc, TRANSPARENT);
		draw_text(dc, hint, &mut bounds, text_flags(props.text_style()));
		SelectObject(dc, previous);
		ReleaseDC(Some(control), dc);
		let _ = ShowCaret(Some(control));
	}
}

fn paint(widget: &Widget, hwnd: HWND) {
	let mut paint = PAINTSTRUCT::default();
	let mut bounds = RECT::default();
	// SAFETY: Begin/EndPaint bracket all use of this thread-local paint DC.
	unsafe {
		let dc = BeginPaint(hwnd, &raw mut paint);
		GetClientRect(hwnd, &raw mut bounds).expect("owned frame has a client rectangle");

		if let Some(behind) = crate::behind::brush(widget, hwnd, dc) {
			FillRect(dc, &raw const bounds, behind.0);
		} else {
			FillRect(dc, &raw const bounds, widget.brush.borrow().0);
		}

		// The frame around a scroll document draws the border.
		if widget.document != Some(hwnd) {
			paint_content(widget, dc, bounds, POINT::default());
		}

		let _ = EndPaint(hwnd, &raw const paint);
	}
}

/// Paints what a widget draws over its background into `dc`, with the frame's
/// top left corner at `at`.
pub(crate) fn paint_content(widget: &Widget, dc: HDC, bounds: RECT, at: POINT) {
	let props = widget.props.borrow();
	// SAFETY: The caller lends a live DC, which gets its state back.
	unsafe {
		let mut before = POINT::default();
		let _ = SetViewportOrgEx(dc, at.x, at.y, Some(&raw mut before));
		let previous_font = SelectObject(dc, widget.font.borrow().0.into());
		let foreground = widget.foreground();

		SetTextColor(dc, rgb(foreground));
		SetBkMode(dc, TRANSPARENT);

		if let Some(bitmap) = widget.rive.borrow().as_ref() {
			if !bitmap.paint(dc, bounds.right, bounds.bottom) {
				*widget.image_error.borrow_mut() = Some("native Rive bitmap paint failed".into());
			}
		} else if let Some(image) = widget.image.borrow().as_ref() {
			paint_image(dc, image, bounds.right, bounds.bottom);
		}

		if widget.kind == NativeKind::ActivityIndicator
			&& widget.props.borrow().running.unwrap_or(true)
		{
			let radius = f64::from(bounds.right.min(bounds.bottom).max(0)) * 0.34;

			for index in 0..12 {
				let angle = f64::from(index) * std::f64::consts::TAU / 12.0;
				let alpha = ((index + 12 - widget.phase.get() % 12) % 12 + 1) as u8;
				let background = widget.background();
				let channel = |value, backdrop| {
					((u32::from(value) * u32::from(alpha)
						+ u32::from(backdrop) * u32::from(12 - alpha))
						/ 12) as u8
				};
				let brush = Brush::new(Color::rgba(
					channel(foreground.red(), background.red()),
					channel(foreground.green(), background.green()),
					channel(foreground.blue(), background.blue()),
					255,
				));
				let previous = SelectObject(dc, brush.0.into());
				let x = (f64::from(bounds.right) / 2.0 + angle.cos() * radius).round() as i32;

				let y = (f64::from(bounds.bottom) / 2.0 + angle.sin() * radius).round() as i32;
				let _ = Ellipse(dc, x - 2, y - 2, x + 3, y + 3);
				SelectObject(dc, previous);
			}
		}

		let border = (props.border_width.unwrap_or(0.0) * widget.scale())
			.round()
			.max(0.0) as i32;

		if border > 0 {
			let brush = Brush::new(props.border_color.unwrap_or(foreground));

			for inset in 0..border.min(bounds.right.min(bounds.bottom) / 2) {
				let rect = RECT {
					left: inset,
					top: inset,
					right: bounds.right - inset,
					bottom: bounds.bottom - inset,
				};
				FrameRect(dc, &raw const rect, brush.0);
			}
		}

		SelectObject(dc, previous_font);
		let _ = SetViewportOrgEx(dc, before.x, before.y, None);

		// The drawing is content, painted over the background and border.
		if let Some(vector) = widget.vector.borrow().as_ref() {
			vector.paint(dc, [at.x as f32, at.y as f32]);
		}
	}
}

/// Paints the part of a drawing that falls outside its frame into its group.
/// The group's region limits it to the drawing's ink, whose anti-aliased
/// fringe blends over the parent's background.
fn paint_overflow(widget: &Widget, dc: HDC, dirty: &RECT) {
	let vector = widget.vector.borrow();
	let Some(vector) = vector.as_ref() else {
		return;
	};
	let scale = widget.scale();
	let [left, top, _, _] = widget.composition_bounds.get();
	let backdrop = Brush::new(widget.backdrop());
	// SAFETY: The caller's paint DC is live for this synchronous call.
	unsafe {
		FillRect(dc, dirty, backdrop.0);
	}
	// The frame sits at the same rounded offset `place` gives it.
	vector.paint(dc, [(-left * scale).round(), (-top * scale).round()]);
}

fn paint_button(widget: &Widget, draw: &NMCUSTOMDRAW) {
	let props = widget.props.borrow();
	let mut bounds = draw.rc;
	let foreground = widget.foreground();

	// SAFETY: The native custom-draw DC is borrowed for this synchronous call.
	unsafe {
		FillRect(draw.hdc, &raw const bounds, widget.brush.borrow().0);

		// Held pressables, and buttons that draw their own background,
		// border, or corners, show their `active:` utilities or the
		// renderer's dim. A button painted here only for its text color
		// stands in for native chrome, so it keeps a pressed highlight.
		if widget.kind == NativeKind::Button
			&& !props.is_custom_drawn()
			&& (draw.uItemState & CDIS_SELECTED).0 != 0
		{
			let background = widget.background();
			let channel = |value| (u16::from(value) * 7 / 8) as u8;
			let pressed = Brush::new(Color::rgba(
				channel(background.red()),
				channel(background.green()),
				channel(background.blue()),
				255,
			));
			FillRect(draw.hdc, &raw const bounds, pressed.0);
		}
		let previous = SelectObject(draw.hdc, widget.font.borrow().0.into());
		SetTextColor(draw.hdc, rgb(foreground));
		SetBkMode(draw.hdc, TRANSPARENT);

		if matches!(
			widget.kind,
			NativeKind::Switch | NativeKind::Checkbox | NativeKind::Radio
		) {
			let edge = (bounds.bottom - bounds.top).min(20);
			let mut glyph = RECT {
				left: 0,
				top: (bounds.bottom - edge) / 2,
				right: edge,
				bottom: i32::midpoint(bounds.bottom, edge),
			};
			let mut flags = if widget.kind == NativeKind::Radio {
				DFCS_BUTTONRADIO
			} else {
				DFCS_BUTTONCHECK
			};

			if props.checked.unwrap_or(false) {
				flags |= DFCS_CHECKED;
			}

			if !widget.interactive() {
				flags |= DFCS_INACTIVE;
			}

			let _ = DrawFrameControl(draw.hdc, &raw mut glyph, DFC_BUTTON, flags);
			bounds.left = edge + 5;
		} else if widget.kind == NativeKind::Button && props.border_width.unwrap_or(0.0) == 0.0 {
			FrameRect(draw.hdc, &raw const bounds, widget.brush.borrow().0);
		}

		if widget.kind != NativeKind::Pressable {
			let mut style = props.text_style();

			if widget.kind == NativeKind::Button {
				style.text_align = props
					.text_align
					.unwrap_or(leptoskit_native::TextAlign::Center);
			}

			let align = text_flags(style) & !DT_WORDBREAK;
			draw_text(
				draw.hdc,
				props.text.as_deref().unwrap_or(""),
				&mut bounds,
				align | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
			);
		}

		if (draw.uItemState & CDIS_FOCUS).0 != 0 {
			let mut focus = draw.rc;
			focus.left += 2;
			focus.top += 2;
			focus.right -= 2;
			focus.bottom -= 2;
			let _ = DrawFocusRect(draw.hdc, &raw const focus);
		}

		SelectObject(draw.hdc, previous);
	}
}

fn paint_image(dc: HDC, image: &image::RgbaImage, width: i32, height: i32) {
	let info = BITMAPINFO {
		bmiHeader: BITMAPINFOHEADER {
			biSize: size_of::<BITMAPINFOHEADER>() as u32,
			biWidth: image.width() as i32,
			biHeight: -(image.height() as i32),
			biPlanes: 1,
			biBitCount: 32,
			biCompression: BI_RGB.0,
			..Default::default()
		},
		..Default::default()
	};
	let mut bits = std::ptr::null_mut();
	// SAFETY: CreateDIBSection allocates exactly width*height BGRA pixels. The
	// bitmap is deselected before deletion, and premultiplication matches GDI's
	// AC_SRC_ALPHA contract rather than discarding source transparency.
	unsafe {
		let bitmap = CreateDIBSection(
			Some(dc),
			&raw const info,
			DIB_RGB_COLORS,
			&raw mut bits,
			None,
			0,
		)
		.expect("Windows could not allocate an image bitmap");
		let destination = std::slice::from_raw_parts_mut(bits.cast::<u8>(), image.as_raw().len());

		for (source, destination) in image
			.as_raw()
			.as_chunks::<4>()
			.0
			.iter()
			.zip(destination.as_chunks_mut::<4>().0)
		{
			let alpha = u16::from(source[3]);
			destination[0] = ((u16::from(source[2]) * alpha + 127) / 255) as u8;
			destination[1] = ((u16::from(source[1]) * alpha + 127) / 255) as u8;
			destination[2] = ((u16::from(source[0]) * alpha + 127) / 255) as u8;
			destination[3] = source[3];
		}

		let memory = CreateCompatibleDC(Some(dc));
		let previous = SelectObject(memory, bitmap.into());
		assert!(
			AlphaBlend(
				dc,
				0,
				0,
				width,
				height,
				memory,
				0,
				0,
				image.width() as i32,
				image.height() as i32,
				BLENDFUNCTION {
					BlendOp: AC_SRC_OVER as u8,
					BlendFlags: 0,
					SourceConstantAlpha: 255,
					AlphaFormat: AC_SRC_ALPHA as u8
				}
			)
			.as_bool(),
			"Windows could not paint an image"
		);
		SelectObject(memory, previous);
		let _ = DeleteDC(memory);
		let _ = DeleteObject(bitmap.into());
	}
}
