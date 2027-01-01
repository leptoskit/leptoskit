//! The mutation consumer and the UI-thread-owned window tree.

use std::cell::Cell;
use std::cell::RefCell;
use std::os::windows::ffi::OsStringExt;
use std::rc::Rc;
use std::rc::Weak;
use std::sync::Arc;

use leptoskit_native::Aria;
use leptoskit_native::Color;
use leptoskit_native::Live;
use leptoskit_native::Mutation;
use leptoskit_native::MutationList;
use leptoskit_native::NativeBackend;
use leptoskit_native::NativeKind;
use leptoskit_native::NativeProps;
use leptoskit_native::Progress;
use leptoskit_native::Role;
use leptoskit_native::SharedTextMeasurer;
use leptoskit_yoga::NodeId;
use leptoskit_yoga::Rect;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::SystemServices::SS_CENTER;
use windows::Win32::System::SystemServices::SS_LEFT;
use windows::Win32::System::SystemServices::SS_NOPREFIX;
use windows::Win32::System::SystemServices::SS_RIGHT;
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::Controls::*;
use windows::Win32::UI::HiDpi::GetSystemMetricsForDpi;
use windows::Win32::UI::Input::KeyboardAndMouse::EnableWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::GetFocus;
use windows::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled;
use windows::Win32::UI::Input::KeyboardAndMouse::SetFocus;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::GUID;
use windows::core::PCWSTR;
use windows::core::w;

use crate::drawing::Brush;
use crate::drawing::Font;
use crate::drawing::WindowsTextMeasurer;
use crate::events::EventListener;
use crate::events::EventSink;
use crate::events::install_subclass;
use crate::keys::KeyListener;
use crate::overlay::Shell;
use crate::pointer::Tooltip;
use crate::pointer::sync_tooltip;
use crate::vector::Region;

const FRAME_CLASS: PCWSTR = w!("Leptoskit.NativeFrame");
/// Windows's own `BUTTON` under a name of ours. NVDA reads a window called
/// `BUTTON` through MSAA, which knows neither links, tabs, nor what is pressed
/// or expanded; under another name it asks our UI Automation provider.
const BUTTON_CLASS: PCWSTR = w!("Leptoskit.NativeButton");
pub(crate) const SLIDER_TICKS: i32 = 1_000_000;

/// A Win32 renderer owned by the thread on which it was created.
///
/// Install an event listener before showing the tree. The listener runs outside
/// backend borrows and may synchronously reconcile or delete the firing widget.
/// Controls restore the latest committed value after each proposal.
pub struct WindowsBackend {
	pub(crate) widgets: Vec<Option<Rc<Widget>>>,
	pub(crate) sink: Rc<EventSink>,
	parking: HWND,
	accessibility: Rc<Accessibility>,
	dark: bool,
	host: Rc<Cell<HWND>>,
	dpi: Rc<Cell<u32>>,
	applying: bool,
}

impl std::fmt::Debug for WindowsBackend {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.debug_struct("WindowsBackend")
			.field("widgets", &self.widgets.iter().flatten().count())
			.finish_non_exhaustive()
	}
}

pub(crate) struct Widget {
	pub id: NodeId,
	pub kind: NativeKind,
	pub frame: HWND,
	pub composition: HWND,
	pub control: Option<HWND>,
	pub document: Option<HWND>,
	pub props: RefCell<NativeProps>,
	pub parent: RefCell<Weak<Self>>,
	pub children: RefCell<Vec<Rc<Self>>>,
	pub layout: Cell<[f32; 4]>,
	pub composition_bounds: Cell<[f32; 4]>,
	pub scroll: Cell<[i32; 2]>,
	pub extent: Cell<[i32; 2]>,
	pub animating: Cell<bool>,
	pub phase: Cell<u32>,
	/// Whether a button's native pushed state was last reported as held.
	pub pushed: Cell<bool>,
	pub alive: Cell<bool>,
	pub frame_alive: Cell<bool>,
	pub control_alive: Cell<bool>,
	pub document_alive: Cell<bool>,
	pub composition_alive: Cell<bool>,
	destroying: Cell<bool>,
	detached: Cell<bool>,
	pub dark: Cell<bool>,
	pub font: RefCell<Font>,
	pub brush: RefCell<Brush>,
	/// What the control of a label last filled its background with, when that
	/// is more than one color.
	pub behind: RefCell<Option<Brush>>,
	pub image: RefCell<Option<image::RgbaImage>>,
	pub rive: RefCell<Option<crate::rive::Bitmap>>,
	pub image_error: RefCell<Option<String>>,
	/// A drawing's GDI+ objects and painted region, refreshed with the
	/// composition bounds on every placement and rebuilt only when the
	/// drawing, frame size, or DPI changes.
	pub vector: RefCell<Option<crate::vector::Prepared>>,
	pub sink: Rc<EventSink>,
	pub host: Rc<Cell<HWND>>,
	pub dpi: Rc<Cell<u32>>,
	pub parking: HWND,
	decorative_annotation: Cell<bool>,
	/// Whether the group is layered and must repaint its placed subtree into
	/// its own redirection surface.
	repaint_group: Cell<bool>,
	accessibility: Rc<Accessibility>,
	/// Set for a `Modal` or `Popover`: its windows show in a popup window
	/// of their own, not in its parent's.
	pub shell: Option<Shell>,
	/// The lines of a `Select`.
	pub lines: Option<crate::select::Lines>,
	/// The hint shown while the pointer rests over the widget.
	pub tooltip: RefCell<Option<Tooltip>>,
	/// Whether an empty text area last drew its placeholder.
	pub hinted: Cell<bool>,
	/// Optional opt-in controlled text view attached to a `TextArea`.
	pub text_view: RefCell<Option<Rc<crate::text_view::TextViewState>>>,
	/// This widget, for the callbacks of the windows it owns.
	this: Weak<Self>,
}

/// What screen readers are told about standard windows, on top of what the
/// windows say themselves.
///
/// Windows may refuse any of it, and Wine refuses all of it. That costs a
/// screen reader a detail, and must never cost the user the app.
pub(crate) struct Accessibility(Option<IAccPropServices>);

/// The facts a widget's frame and group may have been given.
const FRAME_FACTS: [GUID; 5] = [
	PROPID_ACC_NAME,
	PROPID_ACC_ROLE,
	PROPID_ACC_STATE,
	PROPID_ACC_DESCRIPTION,
	PROPID_ACC_VALUE,
];

impl Accessibility {
	fn services(&self) -> &IAccPropServices {
		self.0.as_ref().expect("COM apartment is live")
	}

	/// States one fact about a window, replacing what was said before.
	pub(crate) fn annotate(&self, hwnd: HWND, fact: GUID, value: &VARIANT) {
		// SAFETY: The call is synchronous, on the thread that owns the
		// window, and only reads the value.
		let _ = unsafe {
			self.services()
				.SetHwndProp(hwnd, OBJID_CLIENT.0 as u32, CHILDID_SELF, fact, value)
		};
	}

	/// States one fact about a window that is words.
	pub(crate) fn annotate_text(&self, hwnd: HWND, fact: GUID, value: &str) {
		let value = wide(value);
		// SAFETY: As in `annotate`; the string outlives the call.
		let _ = unsafe {
			self.services().SetHwndPropStr(
				hwnd,
				OBJID_CLIENT.0 as u32,
				CHILDID_SELF,
				fact,
				PCWSTR(value.as_ptr()),
			)
		};
	}

	/// Takes facts back. Windows refuses this for a window nothing was said
	/// about, which is what it asks for.
	pub(crate) fn retract(&self, hwnd: HWND, facts: &[GUID]) {
		// SAFETY: As in `annotate`.
		let _ = unsafe {
			self.services()
				.ClearHwndProps(hwnd, OBJID_CLIENT.0 as u32, CHILDID_SELF, facts)
		};
	}
}

impl Drop for Accessibility {
	fn drop(&mut self) {
		drop(self.0.take());
		// SAFETY: The last retained widget releases COM on its creating thread,
		// after the last accessibility interface, even during reentrant
		// teardown.
		unsafe {
			CoUninitialize();
		}
	}
}

unsafe extern "system" fn frame_proc(
	hwnd: HWND,
	message: u32,
	wparam: WPARAM,
	lparam: LPARAM,
) -> LRESULT {
	// SAFETY: The initial frame procedure forwards all messages unchanged.
	unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
}

impl WindowsBackend {
	/// Initializes common controls and COM on the calling UI thread.
	///
	/// The thread must use a single-threaded COM apartment. The executable must
	/// include `app.manifest` so Windows permits layered child-window opacity.
	pub fn new() -> windows::core::Result<Self> {
		// SAFETY: Initialization is balanced by Drop; all native ownership
		// remains on this thread because Rc makes the backend neither
		// Send nor Sync.
		unsafe {
			CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
			let result = Self::initialize();

			if result.is_err() {
				CoUninitialize();
			}

			result
		}
	}

	fn initialize() -> windows::core::Result<Self> {
		crate::vector::start()?;
		crate::overlay::register()?;
		// SAFETY: The static class procedure never accesses uninitialized
		// state.
		unsafe {
			InitCommonControlsEx(&INITCOMMONCONTROLSEX {
				dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
				dwICC: ICC_STANDARD_CLASSES | ICC_BAR_CLASSES | ICC_PROGRESS_CLASS,
			})
			.ok()?;
			let instance = GetModuleHandleW(None)?;
			let class = WNDCLASSW {
				lpfnWndProc: Some(frame_proc),
				hInstance: instance.into(),
				lpszClassName: FRAME_CLASS,
				hCursor: LoadCursorW(None, IDC_ARROW)?,
				..Default::default()
			};

			if RegisterClassW(&raw const class) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS
			{
				return Err(windows::core::Error::from_win32());
			}

			let mut button = WNDCLASSW::default();
			GetClassInfoW(None, w!("BUTTON"), &raw mut button)?;
			button.style &= !CS_GLOBALCLASS;
			button.hInstance = instance.into();
			button.lpszClassName = BUTTON_CLASS;

			if RegisterClassW(&raw const button) == 0
				&& GetLastError() != ERROR_CLASS_ALREADY_EXISTS
			{
				return Err(windows::core::Error::from_win32());
			}

			let services = CoCreateInstance(&CAccPropServices, None, CLSCTX_INPROC_SERVER)?;
			let parking = CreateWindowExW(
				WINDOW_EX_STYLE::default(),
				FRAME_CLASS,
				w!(""),
				WS_POPUP,
				0,
				0,
				0,
				0,
				None,
				None,
				Some(instance.into()),
				None,
			)?;

			Ok(Self {
				widgets: Vec::new(),
				sink: Rc::default(),
				parking,
				accessibility: Rc::new(Accessibility(Some(services))),
				dark: false,
				host: Rc::new(Cell::new(parking)),
				dpi: Rc::new(Cell::new(96)),
				applying: false,
			})
		}
	}

	/// Replaces the listener used by actual native input and accessibility
	/// actions.
	pub fn set_event_listener(&mut self, listener: EventListener) {
		*self.sink.listener.borrow_mut() = Some(listener);
	}

	/// Receives each key [`WindowsWindow`](crate::WindowsWindow)'s message
	/// loop takes for this backend's windows, at the element with focus or at
	/// the root, before a control acts on it. The control never sees a key the
	/// listener answers [`EventOutcome::Handled`] for.
	///
	/// Deliver it to the surface as a [`NativeEvent::Key`], which runs the
	/// `on_key` handlers around the element and then the app's shortcuts.
	///
	/// [`EventOutcome::Handled`]: leptoskit_native::EventOutcome::Handled
	/// [`NativeEvent::Key`]: leptoskit_native::NativeEvent::Key
	pub fn set_key_listener(&mut self, listener: KeyListener) {
		*self.sink.keys.borrow_mut() = Some(listener);
	}

	/// Drops the installed event and key listeners so captured references are
	/// released deterministically.
	pub fn clear_listeners(&mut self) {
		let _ = self.sink.listener.take();
		let _ = self.sink.keys.take();
	}

	/// Whether an event or key listener callback is currently executing.
	pub fn has_active_callbacks(&self) -> bool {
		self.sink.has_active_callbacks()
	}

	/// The outer window whose frame is controlled by Yoga.
	pub fn view(&self, id: NodeId) -> Option<HWND> {
		self.widget(id)
			.filter(|widget| widget.alive.get())
			.map(|widget| widget.frame)
	}

	/// The real Windows control, when this primitive contains one.
	pub fn control(&self, id: NodeId) -> Option<HWND> {
		self.widget(id)
			.filter(|widget| widget.alive.get())
			.and_then(|widget| widget.control)
	}

	/// The native grouping window that composites opacity over the entire
	/// subtree, including visible overflow. Its child frame keeps Yoga's
	/// bounds.
	pub fn composition_window(&self, id: NodeId) -> Option<HWND> {
		self.widget(id)
			.filter(|widget| widget.alive.get())
			.map(|widget| widget.composition)
	}

	/// Whether a `Modal`'s or a `Popover`'s window is on screen. `None` for
	/// any other node.
	pub fn overlay_shown(&self, id: NodeId) -> Option<bool> {
		self.widget(id)?.shell.as_ref().map(Shell::is_shown)
	}

	/// The popup window a `Modal` or a `Popover` shows in, once it has been
	/// shown, for native testing.
	pub fn overlay_window(&self, id: NodeId) -> Option<HWND> {
		self.widget(id)?.shell.as_ref()?.window()
	}

	/// The document HWND used by a scroll viewport.
	pub fn scroll_document(&self, id: NodeId) -> Option<HWND> {
		self.widget(id)
			.filter(|widget| widget.alive.get())
			.and_then(|widget| widget.document)
	}

	/// Returns a source-loading diagnostic without printing potentially private
	/// paths.
	pub fn image_error(&self, id: NodeId) -> Option<String> {
		self.widget(id)
			.and_then(|widget| widget.image_error.borrow().clone())
	}

	/// Whether an indicator currently owns a live native animation timer.
	pub fn is_animating(&self, id: NodeId) -> bool {
		self.widget(id).is_some_and(|widget| widget.animating.get())
	}

	pub(crate) fn widget(&self, id: NodeId) -> Option<&Rc<Widget>> {
		self.widgets.get(id.index()).and_then(Option::as_ref)
	}

	pub(crate) fn mount(&self, root: NodeId, host: HWND, dpi: u32) {
		self.host.set(host);
		self.widget(root)
			.expect("mount requires a committed root")
			.refresh_dpi(dpi);
	}

	/// Updates native frames and fonts after a host DPI transition. Obtain a
	/// new immutable text measurer and invalidate surface text layout in
	/// the same host transaction before rendering the next frame.
	pub fn set_dpi(&mut self, dpi: u32) {
		assert!(dpi > 0, "Windows DPI must be positive");
		self.dpi.set(dpi);

		for widget in self
			.widgets
			.iter()
			.flatten()
			.filter(|widget| widget.parent.borrow().upgrade().is_none())
		{
			widget.refresh_dpi(dpi);
		}
	}

	fn refresh_tree(&self) {
		if self.applying {
			return;
		}

		let _suppressed = self.sink.suppress();

		for widget in self.widgets.iter().flatten() {
			if widget.parent.borrow().upgrade().is_none() {
				widget.update_composition_bounds();
				widget.place_tree();
			}
		}

		for widget in self
			.widgets
			.iter()
			.flatten()
			.filter(|widget| widget.document.is_some())
		{
			widget.refresh_scroll();
		}
	}
}

impl Region {
	fn offset(&mut self, x: i32, y: i32) {
		// SAFETY: The region is still exclusively owned by this placement.
		assert_ne!(
			unsafe { OffsetRgn(self.0, x, y) },
			RGN_ERROR,
			"Windows could not offset a group clipping region"
		);
	}

	fn union(&mut self, other: &Self) {
		// SAFETY: GDI allows the destination to be the first source. Both
		// regions remain owned by the caller.
		assert_ne!(
			unsafe { CombineRgn(Some(self.0), Some(self.0), Some(other.0), RGN_OR) },
			RGN_ERROR,
			"Windows could not combine group clipping regions"
		);
	}

	fn apply(self, window: HWND) {
		// SAFETY: Only a successful call transfers ownership to Windows.
		// Otherwise the region is still ours and drops on the error path.
		assert_ne!(
			unsafe { SetWindowRgn(window, Some(self.0), true) },
			0,
			"Windows could not apply a group clipping region"
		);
		std::mem::forget(self);
	}
}

impl Widget {
	pub fn scale(&self) -> f32 {
		self.dpi.get() as f32 / 96.0
	}

	pub fn viewport(&self) -> RECT {
		let mut client = RECT::default();
		// SAFETY: This query only receives a live window owned by this widget.
		unsafe {
			GetClientRect(self.frame, &raw mut client)
				.expect("owned viewport has a client rectangle");
		}
		let border = (self.props.borrow().border_width.unwrap_or(0.0).max(0.0) * self.scale())
			.round() as i32;
		client.left = border.min(client.right / 2);
		client.top = border.min(client.bottom / 2);
		client.right = (client.right - border).max(client.left);
		client.bottom = (client.bottom - border).max(client.top);
		client
	}

	pub fn place_tree(&self) {
		self.place_group(None);
	}

	fn place_group(&self, parent: Option<&mut Region>) {
		if !self.alive.get() {
			return;
		}

		let (x, y) = self.place();
		self.refresh_state();

		let mut region = self.frame_region();
		let overflow = !self.clips();
		for child in self.children.borrow().iter() {
			child.place_group(overflow.then_some(&mut region));
		}

		self.stack_children();
		if !self.alive.get() {
			return;
		}

		// Contribute the exact shape while we still own it. A child HWND
		// need not have a readable region during a redraw. Popups have
		// their own window and never contribute to this parent's bounds.
		if let Some(parent) = parent
			&& self.shell.is_none()
			&& self.visible()
		{
			region.offset(x, y);
			parent.union(&region);
			region.offset(-x, -y);
		}

		region.apply(self.composition);
		self.refresh_scroll();
		self.present_overlay();

		self.repaint_layer();
	}

	/// Orders the children's windows. Windows reads them out, and moves
	/// between them with Tab, from the front one to the back one, so the
	/// first child goes in front.
	fn stack_children(&self) {
		let children = self.children.borrow();
		// An overlay's windows are in a popup of their own.
		let groups = children
			.iter()
			.filter(|child| child.shell.is_none() && child.composition_alive.get())
			.collect::<Vec<_>>();
		let bounds = groups
			.iter()
			.map(|child| {
				let [x, y, _, _] = child.layout.get();
				let [left, top, right, bottom] = child.composition_bounds.get();
				[x + left, y + top, x + right, y + bottom]
			})
			.collect::<Vec<_>>();
		let mut in_front = None;

		for index in crate::stacking::front_to_back(&bounds) {
			let group = groups[index].composition;
			// SAFETY: Every group is a live window that this backend owns.
			unsafe {
				let placed = match in_front {
					None => GetWindow(group, GW_HWNDPREV).is_err(),
					Some(window) => GetWindow(window, GW_HWNDNEXT).is_ok_and(|next| next == group),
				};

				if !placed {
					SetWindowPos(
						group,
						Some(in_front.unwrap_or(HWND_TOP)),
						0,
						0,
						0,
						0,
						SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
					)
					.expect("owned group can be stacked");
				}
			}
			in_front = Some(group);
		}
	}

	/// Shows this overlay's window if it is open and takes it down
	/// otherwise, now that the windows inside are placed, and moves focus
	/// into one that has just opened.
	fn present_overlay(&self) {
		let Some(shell) = &self.shell else {
			return;
		};

		let named = self
			.props
			.borrow()
			.overlay
			.as_ref()
			.and_then(|overlay| overlay.initial_focus.clone())
			.and_then(|name| self.named(&name));
		let hint = self.props.borrow().aria().role == Some(Role::Tooltip);
		// A list of suggestions names the field it hangs from, which is
		// typed in while the list is open. A hint is only read, and so is
		// anything else that holds no control: the keyboard would be lost
		// in it.
		let passive = self.kind == NativeKind::Popover
			&& named.as_ref().map_or_else(
				|| hint || !self.holds_control(),
				|target| !target.is_inside(self),
			);

		if !shell.present(self, passive) {
			return;
		}

		if hint && let Some(this) = self.this.upgrade() {
			let words = crate::accessibility::words(self);
			crate::accessibility::say(&this, &words, Live::Polite);
		}

		if !passive || named.is_some() {
			shell.focus(
				named.and_then(|target| target.control.filter(|_| target.control_alive.get())),
			);
		}
	}

	/// Whether Tab stops at something inside this.
	fn holds_control(&self) -> bool {
		self.children.borrow().iter().any(|child| {
			let stops = child.control.is_some_and(|control| {
				// SAFETY: The query accepts any window handle, live or not.
				let style = unsafe { GetWindowLongPtrW(control, GWL_STYLE) } as u32;
				style & WS_TABSTOP.0 != 0
			});

			child.interactive() && (stops || child.holds_control())
		})
	}

	/// The widget in this tree whose `id` is `name`.
	pub(crate) fn named(&self, name: &str) -> Option<Rc<Self>> {
		let mut root = self.this.upgrade()?;

		loop {
			let parent = root.parent.borrow().upgrade();
			let Some(parent) = parent else {
				break;
			};
			root = parent;
		}

		root.find(name)
	}

	/// Whether this is `ancestor` or somewhere inside it.
	fn is_inside(self: &Rc<Self>, ancestor: &Self) -> bool {
		let mut current = Some(Rc::clone(self));

		while let Some(widget) = current {
			if std::ptr::eq(&raw const *widget, ancestor) {
				return true;
			}

			current = widget.parent.borrow().upgrade();
		}

		false
	}

	fn find(self: &Rc<Self>, name: &str) -> Option<Rc<Self>> {
		if self.props.borrow().id.as_deref() == Some(name) {
			return Some(Rc::clone(self));
		}

		self.children
			.borrow()
			.iter()
			.find_map(|child| child.find(name))
	}

	/// Places the tree again once its host is visible, so that an overlay
	/// that was already open shows.
	pub(crate) fn show_overlays(&self) {
		let _suppressed = self.sink.suppress();
		self.update_composition_bounds();
		self.place_tree();
	}

	/// Paints a layered group's placed subtree into its own redirection
	/// surface. That surface only receives its children's paint while the
	/// group is visible, and repainting the host does not reach it, so content
	/// placed while the group or its host was hidden left it empty. Hidden
	/// groups stay pending until [`Self::repaint_layers`] runs after showing.
	fn repaint_layer(&self) {
		// SAFETY: The group is a live window owned by this widget.
		unsafe {
			if self.repaint_group.get() && IsWindowVisible(self.composition).as_bool() {
				self.repaint_group.set(false);
				let _ = RedrawWindow(
					Some(self.composition),
					None,
					None,
					RDW_INVALIDATE | RDW_ERASE | RDW_FRAME | RDW_ALLCHILDREN | RDW_UPDATENOW,
				);
			}
		}
	}

	/// Repaints every pending layered group in this subtree, after its host
	/// becomes visible.
	pub fn repaint_layers(&self) {
		if !self.alive.get() {
			return;
		}

		self.repaint_layer();

		for child in self.children.borrow().iter() {
			child.repaint_layers();
		}
	}

	pub fn refresh_dpi(&self, dpi: u32) {
		let _suppressed = self.sink.suppress();
		self.dpi.set(dpi);
		self.refresh_fonts();
		self.update_composition_bounds();
		self.place_tree();
	}

	fn refresh_fonts(&self) {
		if !self.alive.get() {
			return;
		}

		let props = self.props.borrow().clone();
		self.update_props(&props);

		for child in self.children.borrow().iter() {
			child.refresh_fonts();
		}
	}

	/// This widget, for what outlives a borrow of it.
	pub fn this(&self) -> Option<Rc<Self>> {
		self.this.upgrade()
	}

	pub fn is_label(&self) -> bool {
		matches!(
			self.kind,
			NativeKind::Text | NativeKind::TextRun | NativeKind::RichText
		)
	}

	/// Whether this is a label that has no background of its own.
	pub fn shows_behind(&self) -> bool {
		self.is_label()
			&& self
				.props
				.borrow()
				.background
				.is_none_or(|color| color.alpha() == 0)
	}

	/// Whether the frame draws more than a color and a border.
	pub fn has_picture(&self) -> bool {
		self.vector.borrow().is_some()
			|| self.image.borrow().is_some()
			|| self.rive.borrow().is_some()
	}

	pub fn clips(&self) -> bool {
		let props = self.props.borrow();
		self.kind == NativeKind::ScrollView
			|| props.clip == Some(true)
			|| props.corner_radius.unwrap_or(0.0) > 0.0
	}

	/// Whether the Yoga-sized frame draws anything of its own. A transparent,
	/// unclipped container draws nothing, so its group's region excludes the
	/// frame: overlapping siblings beneath stay visible and receive input,
	/// as they do on every other backend. A transparent, unclipped drawing
	/// likewise only covers its ink. A root always paints the backend's
	/// default background over the host.
	pub fn paints_frame(&self) -> bool {
		let props = self.props.borrow();
		!matches!(self.kind, NativeKind::View | NativeKind::Vector)
			|| self.parent.borrow().upgrade().is_none()
			|| self.clips()
			|| props.background.is_some_and(|color| color.alpha() > 0)
			|| props.border_width.unwrap_or(0.0) > 0.0
	}

	/// The alpha of a translucent background on a childless, borderless
	/// container, such as a modal scrim. Its group window blends the
	/// unflattened color with this alpha, so the siblings beneath show
	/// through. A translucent background behind text, controls, or children
	/// is flattened over the nearest ancestor background instead, because a
	/// classic child window cannot blend its own content per pixel.
	fn backdrop_alpha(&self) -> Option<u8> {
		let props = self.props.borrow();
		let alpha = props.background?.alpha();
		(self.kind == NativeKind::View
			&& (1..u8::MAX).contains(&alpha)
			&& props.border_width.unwrap_or(0.0) <= 0.0
			&& self.children.borrow().is_empty())
		.then_some(alpha)
	}

	/// How opaque the group window is, from 0 to 1.
	pub fn group_opacity(&self) -> f32 {
		self.props.borrow().opacity.unwrap_or(1.0).clamp(0.0, 1.0)
			* f32::from(self.backdrop_alpha().unwrap_or(u8::MAX))
			/ 255.0
	}

	/// The color this widget's frame fills with.
	fn fill(&self) -> Color {
		match (self.backdrop_alpha(), self.props.borrow().background) {
			(Some(_), Some(color)) => Color::rgba(color.red(), color.green(), color.blue(), 255),
			_ => self.background(),
		}
	}

	fn update_composition_bounds(&self) {
		let [_, _, width, height] = self.layout.get();
		let mut bounds = [0.0_f32, 0.0_f32, width, height];
		self.update_vector();

		// Ink painted past an unclipped drawing's frame is visible overflow.
		if !self.clips()
			&& let Some(ink) = self
				.vector
				.borrow()
				.as_ref()
				.and_then(|vector| vector.ink().bounds())
		{
			let scale = self.scale();
			bounds = [
				bounds[0].min(ink.left as f32 / scale),
				bounds[1].min(ink.top as f32 / scale),
				bounds[2].max(ink.right as f32 / scale),
				bounds[3].max(ink.bottom as f32 / scale),
			];
		}

		for child in self.children.borrow().iter() {
			child.update_composition_bounds();

			// An overlay's windows are in a popup of their own.
			if self.clips() || !child.visible() || child.shell.is_some() {
				continue;
			}

			let [x, y, _, _] = child.layout.get();
			let [left, top, right, bottom] = child.composition_bounds.get();
			bounds = [
				bounds[0].min(x + left),
				bounds[1].min(y + top),
				bounds[2].max(x + right),
				bounds[3].max(y + bottom),
			];
		}

		self.composition_bounds.set(bounds);
	}

	/// Prepares a drawing for its current frame, drawing, and DPI, keeping
	/// the prepared one when none of them changed.
	fn update_vector(&self) {
		let [_, _, width, height] = self.layout.get();
		let size = [width, height];
		let scale = self.scale();
		let props = self.props.borrow();
		let mut vector = self.vector.borrow_mut();

		let Some(drawing) = props
			.drawing
			.as_ref()
			.filter(|_| self.kind == NativeKind::Vector)
		else {
			*vector = None;

			return;
		};

		if !vector
			.as_mut()
			.is_some_and(|prepared| prepared.reuse(drawing, size, scale))
		{
			*vector = Some(crate::vector::Prepared::new(drawing, size, scale));
		}
	}

	fn place(&self) -> (i32, i32) {
		let [mut x, mut y, width, height] = self.layout.get();
		let [left, top, right, bottom] = self.composition_bounds.get();
		x += left;
		y += top;
		let physical_parent = self
			.parent
			.borrow()
			.upgrade()
			.map_or(self.host.get(), |parent| {
				if parent.clips() {
					if parent.document.is_some() {
						let border = parent.props.borrow().border_width.unwrap_or(0.0).max(0.0);
						x -= border;
						y -= border;
					}

					parent.content()
				} else {
					let [parent_left, parent_top, _, _] = parent.composition_bounds.get();
					x -= parent_left;
					y -= parent_top;
					parent.composition
				}
			});
		let parent_destroyed = self
			.parent
			.borrow()
			.upgrade()
			.is_some_and(|parent| !parent.alive.get());
		let physical_parent = if self.detached.get() || parent_destroyed {
			self.parking
		} else {
			physical_parent
		};
		// An overlay's own frame goes in its popup window while it is open,
		// and waits in the parking window while it is not.
		let physical_parent = match (&self.shell, self.this.upgrade()) {
			(Some(shell), Some(this)) => match shell.arrange(&this) {
				Some((window, offset_x, offset_y)) => {
					x = offset_x + left;
					y = offset_y + top;
					window
				}
				None => self.parking,
			},
			_ => physical_parent,
		};

		let scale = self.scale();
		let opacity = self.group_opacity();
		let x = (x * scale).round() as i32;
		let y = (y * scale).round() as i32;
		// SAFETY: The group encloses the union of visible overflow while the
		// actual frame retains Yoga's dimensions. Native group alpha therefore
		// composites overlapping descendants together, rather than fading each
		// sibling independently. Explicit clipping still uses the
		// frame/document.
		unsafe {
			if GetParent(self.composition).ok() != Some(physical_parent) {
				if physical_parent == self.parking {
					keep_keyboard(self.composition);
				}

				SetParent(self.composition, Some(physical_parent))
					.expect("owned group can be reparented");
			}

			SetWindowPos(
				self.composition,
				None,
				x,
				y,
				((right - left) * scale).round().max(0.0) as i32,
				((bottom - top) * scale).round().max(0.0) as i32,
				SWP_NOZORDER | SWP_NOACTIVATE,
			)
			.expect("owned group accepts overflow bounds");
			SetWindowPos(
				self.frame,
				Some(HWND_BOTTOM),
				(-left * scale).round() as i32,
				(-top * scale).round() as i32,
				(width * scale).round().max(0.0) as i32,
				(height * scale).round().max(0.0) as i32,
				SWP_NOACTIVATE,
			)
			.expect("owned native frame accepts Yoga bounds");
			let style = GetWindowLongW(self.composition, GWL_EXSTYLE) as u32;

			if opacity < 1.0 {
				SetWindowLongW(
					self.composition,
					GWL_EXSTYLE,
					(style | WS_EX_LAYERED.0) as i32,
				);
				SetLayeredWindowAttributes(
					self.composition,
					COLORREF(0),
					(opacity * 255.0).round() as u8,
					LWA_ALPHA,
				)
				.expect("child opacity requires the documented application manifest");
				self.repaint_group.set(true);
			} else if style & WS_EX_LAYERED.0 != 0 {
				SetWindowLongW(
					self.composition,
					GWL_EXSTYLE,
					(style & !WS_EX_LAYERED.0) as i32,
				);
			}

			// Windows caches the extended style until a frame change.
			if (opacity < 1.0) != (style & WS_EX_LAYERED.0 != 0) {
				SetWindowPos(
					self.composition,
					None,
					0,
					0,
					0,
					0,
					SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
				)
				.expect("owned group accepts its changed extended style");
			}
		}
		self.layout_control();
		self.update_region();
		(x, y)
	}

	fn frame_region(&self) -> Region {
		let scale = self.scale();
		let [left, top, _, _] = self.composition_bounds.get();
		let [_, _, width, height] = self.layout.get();
		let radius = self
			.props
			.borrow()
			.corner_radius
			.unwrap_or(0.0)
			.max(0.0)
			.min(width.min(height) / 2.0)
			* scale;
		// SAFETY: Each constructor returns a fresh region owned by this group.
		let shape = unsafe {
			if !self.paints_frame() {
				CreateRectRgn(0, 0, 0, 0)
			} else if radius > 0.0 {
				CreateRoundRectRgn(
					0,
					0,
					(width * scale).round() as i32 + 1,
					(height * scale).round() as i32 + 1,
					(radius * 2.0).round() as i32,
					(radius * 2.0).round() as i32,
				)
			} else {
				CreateRectRgn(
					0,
					0,
					(width * scale).round() as i32,
					(height * scale).round() as i32,
				)
			}
		};
		assert!(
			!shape.is_invalid(),
			"Windows could not create a group clipping region"
		);
		let mut region = Region(shape);

		// A clipped group already covers its whole frame, including all
		// the ink inside it. Only unclipped ink can extend the region.
		if !self.clips()
			&& let Some(vector) = self.vector.borrow().as_ref()
		{
			region.union(vector.ink());
		}

		region.offset(
			(-left * scale).round() as i32,
			(-top * scale).round() as i32,
		);
		region
	}

	/// The opaque color behind this widget: its parent's background, or the
	/// window's for a root.
	pub fn backdrop(&self) -> Color {
		self.parent.borrow().upgrade().map_or(
			if self.dark.get() {
				Color::rgba(32, 32, 32, 255)
			} else {
				Color::rgba(255, 255, 255, 255)
			},
			|parent| parent.background(),
		)
	}

	pub fn background(&self) -> Color {
		let parent = self.backdrop();
		let Some(color) = self.props.borrow().background else {
			return parent;
		};
		let alpha = u32::from(color.alpha());
		let channel = |foreground, background| {
			((u32::from(foreground) * alpha + u32::from(background) * (255 - alpha) + 127) / 255)
				as u8
		};
		Color::rgba(
			channel(color.red(), parent.red()),
			channel(color.green(), parent.green()),
			channel(color.blue(), parent.blue()),
			255,
		)
	}

	/// The color of the widget's text: the app's, or one that suits the window.
	pub fn foreground(&self) -> Color {
		self.props.borrow().color.unwrap_or(if self.dark.get() {
			Color::rgba(245, 245, 245, 255)
		} else {
			Color::rgba(20, 20, 20, 255)
		})
	}

	pub fn content(&self) -> HWND {
		self.document.unwrap_or(self.frame)
	}

	pub fn interactive(&self) -> bool {
		if !self.alive.get() || self.detached.get() {
			return false;
		}

		let props = self.props.borrow();

		if props.enabled == Some(false) || props.hidden == Some(true) {
			return false;
		}

		self.parent
			.borrow()
			.upgrade()
			.is_none_or(|parent| parent.interactive())
	}

	pub fn visible(&self) -> bool {
		self.alive.get()
			&& !self.detached.get()
			&& self.props.borrow().hidden != Some(true)
			&& self
				.parent
				.borrow()
				.upgrade()
				.is_none_or(|parent| parent.visible())
	}

	pub fn decorative(&self) -> bool {
		self.parent
			.borrow()
			.upgrade()
			.is_some_and(|parent| parent.kind == NativeKind::Pressable || parent.decorative())
	}

	/// The window that stands for this widget: its standard control, or the
	/// group around it and its children when it has none. The others only hold
	/// it.
	pub fn element_window(&self) -> HWND {
		self.control.unwrap_or(self.composition)
	}

	/// Whether something around this widget already reads as one named whole,
	/// the way a labelled link or picture does.
	fn told_by_ancestor(&self) -> bool {
		self.parent.borrow().upgrade().is_some_and(|parent| {
			let props = parent.props.borrow();
			let whole = props.names_itself() && props.aria().role.is_some_and(Role::reads_as_one);
			drop(props);
			whole || parent.told_by_ancestor()
		}) || self.is_all_of_an_item()
	}

	/// Whether this is a list item or a table's cell that goes by the text in
	/// it: it has no name of its own, and no control that could be reached
	/// without it.
	pub fn is_named_by_text(&self) -> bool {
		let props = self.props.borrow();
		let role = props.aria().role;

		(role == Some(Role::ListItem) || crate::accessibility::is_cell(role))
			&& !props.names_itself()
			&& !self.holds_control()
	}

	/// Whether this is the only text in an item or a cell, which goes by it.
	fn is_all_of_an_item(&self) -> bool {
		if self.kind != NativeKind::Text || self.props.borrow().aria().role.is_some() {
			return false;
		}

		let mut around = self.parent.borrow().upgrade();

		while let Some(widget) = around {
			if widget.is_named_by_text() {
				let props = self.props.borrow();

				return props.spoken_text() == Some(crate::accessibility::words(&widget).as_str());
			}

			// The item's text can be in a row of its own, and no further in.
			if widget.props.borrow().aria().role.is_some() {
				return false;
			}

			around = widget.parent.borrow().upgrade();
		}

		false
	}

	/// Whether assistive technology skips this widget: hidden from it by the
	/// app, content that an ancestor already names, or a drawing with neither a
	/// name nor a role, which is decoration as an image without alternative
	/// text is.
	pub fn presentational(&self) -> bool {
		self.decorative()
			|| self.props.borrow().aria().is_hidden()
			|| self.told_by_ancestor()
			|| self.kind == NativeKind::Vector && {
				let props = self.props.borrow();
				!props.names_itself() && props.aria().role.is_none()
			}
	}

	pub fn refresh_state(&self) {
		if !self.alive.get() {
			return;
		}

		let interactive = self.interactive();
		let visible = self.visible()
			&& !(self.kind == NativeKind::ActivityIndicator
				&& self.props.borrow().running == Some(false));
		let decorative = self.presentational();

		if decorative != self.decorative_annotation.replace(decorative) {
			// UI Automation also gets a provider that takes these windows out of
			// its tree; what they draw stays visible.
			for hwnd in [Some(self.frame), Some(self.composition), self.control]
				.into_iter()
				.flatten()
			{
				if decorative {
					self.accessibility.annotate(
						hwnd,
						PROPID_ACC_STATE,
						&msaa_i4(STATE_SYSTEM_INVISIBLE.0 | STATE_SYSTEM_OFFSCREEN.0),
					);
					self.accessibility.annotate_text(hwnd, PROPID_ACC_NAME, "");
				} else {
					self.accessibility.retract(hwnd, &[PROPID_ACC_STATE]);
				}
			}
		}

		let props = self.props.borrow();
		*self.brush.borrow_mut() = Brush::new(self.fill());
		let animate = visible
			&& match self.kind {
				NativeKind::ActivityIndicator => props.running.unwrap_or(true),
				NativeKind::LinearProgressIndicator => {
					props.progress.unwrap_or(Progress::Indeterminate) == Progress::Indeterminate
				}
				_ => false,
			};

		// SAFETY: All handles belong to this widget and remain on its UI
		// thread.
		unsafe {
			let _ = EnableWindow(self.frame, interactive);
			let _ = EnableWindow(self.composition, interactive);
			let _ = ShowWindow(self.frame, if visible { SW_SHOWNA } else { SW_HIDE });
			let _ = ShowWindow(self.composition, if visible { SW_SHOWNA } else { SW_HIDE });

			if let Some(control) = self.control {
				let _ = EnableWindow(control, interactive);
				let _ = InvalidateRect(Some(control), None, true);
			}

			let _ = InvalidateRect(Some(self.frame), None, true);

			if animate != self.animating.replace(animate) {
				if self.kind == NativeKind::LinearProgressIndicator {
					SendMessageW(
						self.control.expect("native progress control"),
						PBM_SETMARQUEE,
						Some(WPARAM(usize::from(animate))),
						Some(LPARAM(40)),
					);
				} else if animate {
					assert_ne!(
						SetTimer(Some(self.frame), 1, 40, None),
						0,
						"Windows could not allocate an animation timer"
					);
				} else {
					let _ = KillTimer(Some(self.frame), 1);
				}
			}
		}
	}

	pub fn restore_control(&self) {
		let Some(control) = self.control else { return };

		if !self.alive.get() {
			return;
		}

		let _suppressed = self.sink.suppress();
		let props = self.props.borrow();
		// SAFETY: Message payloads match the standard native control class.
		unsafe {
			match self.kind {
				kind if kind.is_text_field() => {
					if self.text_view.borrow().is_some() {
						return;
					}

					// A field without a text belongs to the person typing in it.
					let value = props
						.field_text()
						.map(|value| native_lines(self.kind, value));

					let typed = window_text(control);

					if let Some(value) = value.as_deref()
						&& typed != value
					{
						let mut start = 0_u32;
						let mut end = 0_u32;
						SendMessageW(
							control,
							EM_GETSEL,
							Some(WPARAM((&raw mut start) as usize)),
							Some(LPARAM((&raw mut end) as isize)),
						);
						SetWindowTextW(control, PCWSTR(wide(value).as_ptr()))
							.expect("owned edit window accepts text");

						// Windows counts a caret in UTF-16 units. A field
						// nobody is typing in keeps its selection.
						if GetFocus() == control {
							let [old, new] = [typed.as_str(), value]
								.map(|text| text.encode_utf16().collect::<Vec<_>>());
							let caret =
								leptoskit_native::caret_in_new_text(&old, end as usize, &new);
							start = u32::try_from(caret).unwrap_or(end);
							end = start;
						}

						SendMessageW(
							control,
							EM_SETSEL,
							Some(WPARAM(start as usize)),
							Some(LPARAM(end as isize)),
						);
					}
				}
				NativeKind::Switch | NativeKind::Checkbox | NativeKind::Radio => {
					SendMessageW(
						control,
						BM_SETCHECK,
						Some(WPARAM(
							if self.kind == NativeKind::Checkbox && props.indeterminate() {
								BST_INDETERMINATE.0
							} else if props.checked.unwrap_or(false) {
								BST_CHECKED.0
							} else {
								BST_UNCHECKED.0
							} as usize,
						)),
						None,
					);
				}
				NativeKind::Slider => {
					let state = props.slider.unwrap_or_default();
					let position = ((state.value() - state.min()) / (state.max() - state.min())
						* f64::from(SLIDER_TICKS))
					.round() as i32;
					SendMessageW(
						control,
						TBM_SETPOS,
						Some(WPARAM(1)),
						Some(LPARAM(position as isize)),
					);
				}
				NativeKind::Select => {
					if let Some(lines) = &self.lines {
						lines.restore(control);
					}
				}
				_ => {}
			}
		}
	}

	fn update_props(&self, props: &NativeProps) {
		if !self.alive.get() {
			return;
		}

		let old_source = self.props.borrow().source.clone();
		let emptied = props.field_text().is_none() && self.props.borrow().field_text().is_some();

		// A scroll view scrolls when its offset changes, and not again while
		// it holds the same one. The refresh that ends the batch keeps the
		// offset inside what the new layout can reach.
		if let Some(offset) = props.scroll_offset
			&& self.document.is_some()
			&& self.props.borrow().scroll_offset != Some(offset)
		{
			let scale = self.scale();
			self.scroll.set([
				(offset.x.max(0.0) * scale).round() as i32,
				(offset.y.max(0.0) * scale).round() as i32,
			]);
		}

		let before = self.props.replace(props.clone());
		sync_tooltip(self);
		let (style, scale) = (props.text_style(), self.scale());
		let renewed = (!self.font.borrow().fits(style, scale)).then(|| Font::new(style, scale));
		*self.brush.borrow_mut() = Brush::new(self.fill());

		if let Some(control) = self.control {
			let font = renewed
				.as_ref()
				.map_or_else(|| self.font.borrow().0, |font| font.0);
			self.update_control(control, props, font);

			if !crate::accessibility::speaks_for(self, control) {
				crate::accessibility::annotate_control(
					&self.accessibility,
					control,
					self.kind,
					before.aria(),
					props.aria(),
				);
			}
		} else {
			self.annotate_group(props);
		}

		// SAFETY: The frame is a live window owned by this widget.
		unsafe {
			let _ = InvalidateRect(Some(self.frame), None, true);
		}

		if let Some(font) = renewed {
			*self.font.borrow_mut() = font;
		}

		self.restore_control();

		// The app took a field's text away, so the field starts empty.
		if let Some(control) = self.control
			&& emptied
			&& self.kind.is_text_field()
			&& self.text_view.borrow().is_none()
		{
			let _suppressed = self.sink.suppress();
			// SAFETY: The live edit window belongs to this widget.
			unsafe { SetWindowTextW(control, w!("")) }.expect("owned edit window accepts text");
		}

		if self.kind == NativeKind::Image && old_source != props.source {
			let image = props.source.as_deref().map(load_image).transpose();

			match image {
				Ok(image) => {
					*self.image.borrow_mut() = image;
					*self.image_error.borrow_mut() = None;
				}
				Err(error) => {
					*self.image.borrow_mut() = None;
					*self.image_error.borrow_mut() = Some(error);
				}
			}
		}

		self.update_region();
		self.layout_control();
	}

	/// Applies font, direction, accessible name, and kind-specific content to
	/// the widget's standard control.
	fn update_control(&self, control: HWND, props: &NativeProps, font: HFONT) {
		let rtl = props.is_rtl();
		// SAFETY: All message arguments remain alive throughout synchronous
		// calls.
		unsafe {
			// A combo box is laid out anew for every font it gets, which closes
			// its list.
			if SendMessageW(control, WM_GETFONT, None, None).0 != font.0 as isize {
				SendMessageW(
					control,
					WM_SETFONT,
					Some(WPARAM(font.0 as usize)),
					Some(LPARAM(1)),
				);
			}

			let exstyle = GetWindowLongW(control, GWL_EXSTYLE) as u32;
			// A bar has no text to read: its drawing and its mouse positions
			// mirror instead. So does a drop-down list, for its arrow.
			let bar = matches!(
				self.kind,
				NativeKind::Slider | NativeKind::LinearProgressIndicator | NativeKind::Select
			);
			let mirrored = if bar {
				WS_EX_LAYOUTRTL.0
			} else {
				WS_EX_RTLREADING.0
			};

			// A combo box is laid out anew for a style it already has as well.
			if rtl != (exstyle & mirrored != 0) {
				SetWindowLongW(control, GWL_EXSTYLE, (exstyle ^ mirrored) as i32);

				if bar {
					let _ = InvalidateRect(Some(control), None, true);
				}
			}

			let label = if self.decorative() {
				""
			} else {
				props
					.accessibility_label
					.as_deref()
					.or(props.text.as_deref())
					.unwrap_or("")
			};

			self.accessibility
				.annotate_text(control, PROPID_ACC_NAME, label);

			if matches!(
				self.kind,
				NativeKind::Button | NativeKind::Switch | NativeKind::Checkbox | NativeKind::Radio
			) {
				SetWindowTextW(
					control,
					PCWSTR(wide(props.text.as_deref().unwrap_or("")).as_ptr()),
				)
				.expect("owned button accepts title");
			}

			if matches!(self.kind, NativeKind::Text | NativeKind::TextRun) {
				SetWindowTextW(
					control,
					PCWSTR(wide(props.text.as_deref().unwrap_or("")).as_ptr()),
				)
				.expect("owned label accepts text");

				let alignment = match (props.text_align.unwrap_or_default(), rtl) {
					(leptoskit_native::TextAlign::Start, false)
					| (leptoskit_native::TextAlign::End, true) => SS_LEFT.0,
					(leptoskit_native::TextAlign::Center, _) => SS_CENTER.0,
					(leptoskit_native::TextAlign::End, false)
					| (leptoskit_native::TextAlign::Start, true) => SS_RIGHT.0,
				};

				let style = GetWindowLongW(control, GWL_STYLE) as u32;
				SetWindowLongW(control, GWL_STYLE, ((style & !0x1f) | alignment) as i32);
			}

			if self.kind == NativeKind::Pressable {
				SetWindowTextW(control, w!(""))
					.expect("owned pressable accepts an empty visual title");
			}

			if self.kind == NativeKind::Slider {
				let value = props.slider.unwrap_or_default().value().to_string();
				self.accessibility.annotate_text(
					control,
					PROPID_ACC_VALUE,
					props.aria().value_text.as_deref().unwrap_or(&value),
				);
			}

			if self.kind == NativeKind::ColorPicker {
				self.accessibility.annotate_text(
					control,
					PROPID_ACC_VALUE,
					&crate::color::hex(crate::color::shown(props)),
				);
			}
		}

		if self.kind.is_text_field() {
			update_input(control, props, rtl, self.text_view.borrow().is_some());
			// A text area's placeholder is drawn here, not by Windows.
			// SAFETY: The edit control is live.
			unsafe {
				let _ = InvalidateRect(Some(control), None, true);
			}
		}

		if self.kind == NativeKind::LinearProgressIndicator {
			self.update_progress(control, props);
		}

		if let Some(lines) = &self.lines {
			lines.configure(control, props);
		}
	}

	fn update_progress(&self, control: HWND, props: &NativeProps) {
		let progress = props.progress.unwrap_or(Progress::Indeterminate);
		// SAFETY: Message payloads match the standard progress bar class.
		unsafe {
			let style = GetWindowLongW(control, GWL_STYLE) as u32;
			let style = if progress == Progress::Indeterminate {
				style | PBS_MARQUEE
			} else {
				style & !PBS_MARQUEE
			};

			SetWindowLongW(control, GWL_STYLE, style as i32);
			SendMessageW(
				control,
				PBM_SETRANGE32,
				Some(WPARAM(0)),
				Some(LPARAM(10_000)),
			);
			SendMessageW(control, PBM_SETMARQUEE, Some(WPARAM(0)), None);
			self.animating.set(false);

			if let Progress::Determinate(value) = progress {
				SendMessageW(
					control,
					PBM_SETPOS,
					Some(WPARAM((value.get() * 10_000.0).round() as usize)),
					None,
				);
			}
		}
	}

	/// Gives a frame without a standard control its MSAA name, role,
	/// description, and value.
	fn annotate_group(&self, props: &NativeProps) {
		let label = if self.presentational() {
			""
		} else {
			props
				.accessibility_label
				.as_deref()
				.or(props.text.as_deref())
				.unwrap_or("")
		};

		let aria = props.aria();
		self.accessibility
			.annotate_text(self.composition, PROPID_ACC_NAME, label);
		self.accessibility.annotate(
			self.composition,
			PROPID_ACC_ROLE,
			&msaa_i4(msaa_role(aria.role, self.kind)),
		);
		self.accessibility.annotate_text(
			self.composition,
			PROPID_ACC_DESCRIPTION,
			aria.description.as_deref().unwrap_or(""),
		);

		if let Some(value) = aria.value_text.as_deref() {
			self.accessibility
				.annotate_text(self.composition, PROPID_ACC_VALUE, value);
		}
	}

	/// Where the standard control goes in its frame, in pixels: inside the
	/// border, and for text inside the padding too, since layout gives a frame
	/// its element's whole box.
	pub fn control_box(&self) -> RECT {
		let [_, _, width, height] = self.layout.get();
		let scale = self.scale();
		let props = self.props.borrow();
		// A text area's scroll bar belongs at its edge, and the list of a
		// `Select` is as wide as its control, so these keep the padding inside
		// themselves.
		let insets = props
			.content_insets
			.filter(|_| !matches!(self.kind, NativeKind::TextArea | NativeKind::Select))
			.unwrap_or_else(|| {
				let border = props
					.border_width
					.unwrap_or(0.0)
					.max(0.0)
					.min(width.min(height) / 2.0);
				Rect {
					top: border,
					right: border,
					bottom: border,
					left: border,
				}
			});
		let pixels = |length: f32| (length * scale).round() as i32;
		let mut space = RECT {
			left: pixels(insets.left),
			top: pixels(insets.top),
			right: pixels(width - insets.right).max(pixels(insets.left)),
			bottom: pixels(height - insets.bottom).max(pixels(insets.top)),
		};

		// An edit control draws its one line at its top, and a field is
		// taller than its line.
		if self.kind.is_text_field() && self.kind != NativeKind::TextArea {
			let line = self.font.borrow().line_height();
			let extra = (space.bottom - space.top - line).max(0);
			space.top += extra / 2;
			space.bottom -= extra - extra / 2;
		}

		space
	}

	/// Keeps an edit control's text away from its edges: by the app's padding,
	/// or by the little space Windows leaves.
	fn pad_field(&self, control: HWND, space: RECT) {
		let insets = self.props.borrow().content_insets;
		let margin = if insets.is_some() { 0 } else { EC_USEFONTINFO };
		// SAFETY: The edit control is live.
		unsafe {
			SendMessageW(
				control,
				EM_SETMARGINS,
				Some(WPARAM((EC_LEFTMARGIN | EC_RIGHTMARGIN) as usize)),
				Some(LPARAM((margin | (margin << 16)) as isize)),
			);
		}

		if self.kind != NativeKind::TextArea {
			return;
		}

		let scale = self.scale();
		let pixels = |length: f32| (length * scale).round() as i32;
		let mut client = RECT::default();
		// SAFETY: The edit control is live, and the rectangle outlives each
		// synchronous call. Without one, Windows goes back to its own.
		unsafe {
			GetClientRect(control, &raw mut client).expect("owned edit has a client rectangle");
			let text = insets.map(|insets| {
				let left = pixels(insets.left) - space.left;
				let top = pixels(insets.top) - space.top;
				RECT {
					left,
					top,
					right: (client.right + space.left - pixels(insets.right)).max(left + 1),
					bottom: (client.bottom + space.top - pixels(insets.bottom)).max(top + 1),
				}
			});
			SendMessageW(
				control,
				EM_SETRECT,
				None,
				Some(LPARAM(
					text.as_ref()
						.map_or(0, |text| std::ptr::from_ref(text) as isize),
				)),
			);
		}
	}

	fn layout_control(&self) {
		let Some(control) = self.control else { return };
		let space = self.control_box();

		if self.kind == NativeKind::Select {
			crate::select::layout(self, control, space);

			return;
		}

		// SAFETY: The control's client frame stays inside its Yoga-owned outer
		// box.
		unsafe {
			SetWindowPos(
				control,
				Some(HWND_BOTTOM),
				space.left,
				space.top,
				space.right - space.left,
				space.bottom - space.top,
				SWP_NOACTIVATE,
			)
			.expect("owned control accepts layout");
		}

		if self.kind.is_text_field() {
			self.pad_field(control, space);
		}
	}

	/// The shape of a frame with round corners. The caller owns the region.
	pub fn rounded_region(&self) -> Option<HRGN> {
		let [_, _, width, height] = self.layout.get();
		let scale = self.scale();
		let radius = (self
			.props
			.borrow()
			.corner_radius
			.unwrap_or(0.0)
			.max(0.0)
			.min(width.min(height) / 2.0)
			* scale)
			.round() as i32;
		let [width, height] = [
			(width * scale).round() as i32,
			(height * scale).round() as i32,
		];
		// SAFETY: The region is a new handle, which goes to the caller.
		(radius > 0).then(|| unsafe {
			CreateRoundRectRgn(0, 0, width + 1, height + 1, radius * 2, radius * 2)
		})
	}

	pub fn update_region(&self) {
		if !self.alive.get() {
			return;
		}

		// SAFETY: The region is transferred to Windows on success, otherwise
		// deleted here. A parent region clips its entire HWND subtree.
		unsafe {
			if let Some(region) = self.rounded_region() {
				if SetWindowRgn(self.frame, Some(region), true) == 0 {
					let _ = DeleteObject(region.into());
					panic!("Windows could not apply a widget clipping region");
				}
			} else {
				SetWindowRgn(self.frame, None, true);
			}
		}
	}

	pub fn refresh_scroll(&self) {
		let Some(document) = self.document else {
			return;
		};

		if !self.alive.get() {
			return;
		}

		let [_, _, width, height] = self.layout.get();
		let scale = self.scale();
		let [width, height] = [
			(width * scale).round() as i32,
			(height * scale).round() as i32,
		];
		let border =
			(self.props.borrow().border_width.unwrap_or(0.0).max(0.0) * scale).round() as i32;
		// Each child's group bounds already enclose its visible,
		// unclipped descendants, so overflow beyond a child's own frame
		// stays reachable by scrolling.
		let content_extent = self
			.children
			.borrow()
			.iter()
			.filter(|child| child.visible())
			.fold([0, 0], |extent, child| {
				let [x, y, _, _] = child.layout.get();
				let [_, _, right, bottom] = child.composition_bounds.get();
				[
					extent[0].max(((x + right) * scale).round() as i32 - border),
					extent[1].max(((y + bottom) * scale).round() as i32 - border),
				]
			});
		let full = [width - border * 2, height - border * 2];
		let mut bars = [false; 2];

		// SAFETY: System metrics use the same monitor DPI as native allocation.
		let scrollbar = unsafe {
			[
				GetSystemMetricsForDpi(SM_CXVSCROLL, self.dpi.get()),
				GetSystemMetricsForDpi(SM_CYHSCROLL, self.dpi.get()),
			]
		};

		for _ in 0..3 {
			bars = [
				content_extent[0] > full[0] - if bars[1] { scrollbar[0] } else { 0 },
				content_extent[1] > full[1] - if bars[0] { scrollbar[1] } else { 0 },
			];
		}

		// SAFETY: Showing a standard nonclient bar changes the client size
		// before the actual viewport is queried below; neither bar
		// hides the final strip.
		unsafe {
			let _ = ShowScrollBar(self.frame, SB_HORZ, bars[0]);
			let _ = ShowScrollBar(self.frame, SB_VERT, bars[1]);
		}
		let old = self.scroll.get();
		let client = self.viewport();
		let [page_width, page_height] = [
			(client.right - client.left).max(0),
			(client.bottom - client.top).max(0),
		];
		let extent = [
			content_extent[0].max(page_width),
			content_extent[1].max(page_height),
		];
		self.extent.set(extent);
		let offset = [
			old[0].clamp(0, (extent[0] - page_width).max(0)),
			old[1].clamp(0, (extent[1] - page_height).max(0)),
		];
		self.scroll.set(offset);

		// SAFETY: The viewport owns its document and standard scroll bars.
		unsafe {
			SetWindowPos(
				document,
				None,
				client.left - offset[0],
				client.top - offset[1],
				extent[0],
				extent[1],
				SWP_NOZORDER | SWP_NOACTIVATE,
			)
			.expect("owned scroll document accepts its extent");

			for (bar, page, maximum, position) in [
				(SB_HORZ, page_width, extent[0], offset[0]),
				(SB_VERT, page_height, extent[1], offset[1]),
			] {
				SetScrollInfo(
					self.frame,
					bar,
					&SCROLLINFO {
						cbSize: size_of::<SCROLLINFO>() as u32,
						fMask: SIF_RANGE | SIF_PAGE | SIF_POS,
						nMin: 0,
						nMax: maximum.saturating_sub(1),
						nPage: page.max(0) as u32,
						nPos: position,
						..Default::default()
					},
					true,
				);
			}

			let region = CreateRectRgn(
				offset[0],
				offset[1],
				offset[0] + page_width,
				offset[1] + page_height,
			);

			if SetWindowRgn(document, Some(region), true) == 0 {
				let _ = DeleteObject(region.into());
				panic!("Windows could not clip a scroll document to its viewport");
			}
		}
	}

	pub fn destroy(&self) {
		if self.destroying.replace(true) {
			return;
		}

		self.alive.set(false);

		let _suppressed = self.sink.suppress();
		self.animating.set(false);
		self.tooltip.take();

		if let Some(text_view) = self.text_view.take() {
			text_view.retire_on_destroy();
		}

		for child in self.children.borrow().iter() {
			child.destroy();
		}

		// SAFETY: This destroys only the window owned by this widget.
		// Subclasses release their retained callback contexts on
		// WM_NCDESTROY.
		unsafe {
			if self.frame_alive.get() {
				let _ = KillTimer(Some(self.frame), 1);
			}

			if let Some(control) = self.control.filter(|_| self.control_alive.get()) {
				self.accessibility
					.retract(control, &crate::accessibility::CONTROL_FACTS);
			}

			if self.frame_alive.get() {
				self.accessibility.retract(self.frame, &FRAME_FACTS);
			}

			if self.composition_alive.get() {
				self.accessibility.retract(self.composition, &FRAME_FACTS);
				DestroyWindow(self.composition).expect("owned widget group can be destroyed");
			}
		}

		if let Some(shell) = &self.shell {
			shell.close();
		}
	}
}

impl Drop for Widget {
	fn drop(&mut self) {
		self.destroy();
	}
}

impl WindowsBackend {
	/// Has a screen reader say the alerts that came with a batch, once they are
	/// in place.
	fn say_new_alerts(&self, mutations: &MutationList) {
		let absent = Aria::default();

		for mutation in mutations.mutations() {
			if let Mutation::Create { id, kind, props } = mutation
				&& let Some((text, live)) = props.aria().news(&absent, *kind)
				&& let Some(widget) = self.widget(*id)
			{
				crate::accessibility::say(widget, text, live);
			}
		}
	}

	/// Moves keyboard focus to the widget the batch asks to focus, once its
	/// windows are in place.
	///
	/// Only controls in the Tab order take it: buttons, toggles, sliders and
	/// text fields. Text and containers have no window that shows focus, so
	/// those requests leave focus where it was. Events stay held back as for
	/// the rest of the batch.
	fn focus_requested(&self, mutations: &MutationList) {
		let Some(widget) = mutations.focus_target().and_then(|id| self.widget(id)) else {
			return;
		};
		let takes_focus = !matches!(
			widget.kind,
			NativeKind::Text | NativeKind::TextRun | NativeKind::LinearProgressIndicator
		);

		if let NativeKind::Text = widget.kind
			&& let Some(words) = widget.props.borrow().spoken_text()
		{
			crate::accessibility::say(widget, words, Live::Polite);
		}

		let Some(control) = widget
			.control
			.filter(|_| takes_focus && widget.control_alive.get())
		else {
			return;
		};

		// SAFETY: The control is a live window this thread created. The
		// focus messages it sends arrive while events are held back, so no
		// listener runs inside this call.
		unsafe {
			if IsWindowEnabled(control).as_bool() {
				let _ = SetFocus(Some(control));
			}
		}
	}
}

impl NativeBackend for WindowsBackend {
	fn rive_visible(&self, id: NodeId) -> bool {
		let Some(widget) = self.widgets.get(id.index()).and_then(Option::as_ref) else {
			return false;
		};
		// SAFETY: The widget and host windows are owned on this UI thread.
		unsafe {
			if !IsWindowVisible(widget.frame).as_bool() || IsIconic(widget.host.get()).as_bool() {
				return false;
			}

			let mut rect = RECT::default();
			let mut host = RECT::default();

			if GetWindowRect(widget.frame, &raw mut rect).is_err()
				|| GetWindowRect(widget.host.get(), &raw mut host).is_err()
			{
				return false;
			}
			let mut ancestor = widget.parent.borrow().upgrade();

			while let Some(parent) = ancestor {
				if parent.clips() {
					let mut clip = RECT::default();

					if GetWindowRect(parent.frame, &raw mut clip).is_err() {
						return false;
					}

					rect.left = rect.left.max(clip.left);
					rect.top = rect.top.max(clip.top);
					rect.right = rect.right.min(clip.right);
					rect.bottom = rect.bottom.min(clip.bottom);

					if rect.right <= rect.left || rect.bottom <= rect.top {
						return false;
					}
				}

				ancestor = parent.parent.borrow().upgrade();
			}

			rect.right > host.left
				&& rect.bottom > host.top
				&& rect.left < host.right
				&& rect.top < host.bottom
		}
	}

	fn present_rive(&mut self, id: NodeId, frame: &leptoskit_native::RiveFrame<'_>) -> bool {
		let Some(widget) = self.widgets.get(id.index()).and_then(Option::as_ref) else {
			return false;
		};

		if !matches!(widget.kind, NativeKind::Image | NativeKind::Rive) {
			return false;
		}

		let mut storage = widget.rive.borrow_mut();

		if storage.as_ref().is_none_or(|bitmap| !bitmap.matches(frame)) {
			*storage = crate::rive::Bitmap::new(frame);
		}

		let Some(bitmap) = storage.as_mut() else {
			return false;
		};

		if !bitmap.update(frame) {
			return false;
		}

		drop(storage);
		crate::behind::repaint_labels_over(widget);

		// SAFETY: Invalidate the owned native image window; painting reuses the
		// DIB.
		unsafe { InvalidateRect(Some(widget.frame), None, false).as_bool() }
	}

	fn apply(&mut self, mutations: &MutationList) {
		let _suppressed = self.sink.suppress();
		self.applying = true;

		for mutation in mutations.mutations() {
			self.apply_one(mutation);
		}

		self.applying = false;
		self.refresh_tree();
		self.focus_requested(mutations);
		self.say_new_alerts(mutations);
	}

	fn create(&mut self, id: NodeId, kind: NativeKind, props: &NativeProps) {
		let _suppressed = self.sink.suppress();
		let (composition, frame, control, document) = create_windows(self.parking, kind);
		let widget = Rc::new_cyclic(|this| Widget {
			id,
			kind,
			frame,
			composition,
			control,
			document,
			props: RefCell::default(),
			parent: RefCell::default(),
			children: RefCell::default(),
			layout: Cell::new([0.0; 4]),
			composition_bounds: Cell::new([0.0; 4]),
			scroll: Cell::new([0; 2]),
			extent: Cell::new([0; 2]),
			animating: Cell::new(false),
			phase: Cell::new(0),
			pushed: Cell::new(false),
			alive: Cell::new(true),
			frame_alive: Cell::new(true),
			control_alive: Cell::new(control.is_some()),
			document_alive: Cell::new(document.is_some()),
			composition_alive: Cell::new(true),
			destroying: Cell::new(false),
			detached: Cell::new(false),
			dark: Cell::new(self.dark),
			font: RefCell::new(Font::new(props.text_style(), self.dpi.get() as f32 / 96.0)),
			brush: RefCell::new(Brush::new(Color::rgba(255, 255, 255, 255))),
			behind: RefCell::default(),
			image: RefCell::default(),
			rive: RefCell::default(),
			image_error: RefCell::default(),
			vector: RefCell::default(),
			sink: Rc::clone(&self.sink),
			host: Rc::clone(&self.host),
			dpi: Rc::clone(&self.dpi),
			parking: self.parking,
			decorative_annotation: Cell::new(false),
			repaint_group: Cell::new(false),
			accessibility: self.accessibility.clone(),
			shell: matches!(kind, NativeKind::Modal | NativeKind::Popover).then(Shell::new),
			lines: (kind == NativeKind::Select).then(crate::select::Lines::default),
			tooltip: RefCell::default(),
			hinted: Cell::new(false),
			text_view: RefCell::default(),
			this: this.clone(),
		});
		install_subclass(&widget, frame, false);
		install_subclass(&widget, composition, false);

		if let Some(control) = control {
			install_subclass(&widget, control, true);
		}

		if let Some(document) = document {
			install_subclass(&widget, document, false);
		}

		widget.update_props(props);
		self.widgets
			.resize_with(self.widgets.len().max(id.index() + 1), || None);
		assert!(
			self.widgets[id.index()].replace(widget).is_none(),
			"native node ids must be unique"
		);
		self.refresh_tree();
	}

	fn update_props(&mut self, id: NodeId, props: &NativeProps) {
		let _suppressed = self.sink.suppress();

		if let Some(widget) = self.widget(id) {
			let before = {
				let current = widget.props.borrow();
				(current.aria() != props.aria()).then(|| current.aria().clone())
			};
			crate::accessibility::announce_live(widget, props);
			widget.update_props(props);

			if let Some(before) = before {
				crate::accessibility::report_changes(widget, &before);
			}
		}

		self.refresh_tree();
	}

	fn update_layout(&mut self, id: NodeId, x: f32, y: f32, width: f32, height: f32) {
		if let Some(widget) = self.widget(id) {
			widget.layout.set([x, y, width, height]);
		}

		self.refresh_tree();
	}

	fn insert_child(&mut self, parent: NodeId, child: NodeId, index: usize) {
		let parent = Rc::clone(self.widget(parent).expect("insert parent exists"));
		let child = Rc::clone(self.widget(child).expect("insert child exists"));
		*child.parent.borrow_mut() = Rc::downgrade(&parent);
		child.detached.set(false);
		let mut children = parent.children.borrow_mut();
		let index = index.min(children.len());
		children.insert(index, Rc::clone(&child));
		drop(children);
		self.refresh_tree();
	}

	fn remove_child(&mut self, parent: NodeId, child: NodeId) {
		let _suppressed = self.sink.suppress();

		if let Some(parent) = self.widget(parent) {
			parent
				.children
				.borrow_mut()
				.retain(|widget| widget.id != child);
		}

		if let Some(child) = self.widget(child) {
			*child.parent.borrow_mut() = Weak::new();
			child.detached.set(true);

			// An overlay comes down now that it has no parent to show over.
			if let Some(shell) = &child.shell {
				shell.hide();
			}

			// Closing a host destroys its mounted HWNDs before the guest
			// commits the removal, so only a live group is parked.
			if child.composition_alive.get() {
				// SAFETY: Parking keeps detached windows owned until Delete
				// arrives.
				unsafe {
					keep_keyboard(child.composition);
					SetParent(child.composition, Some(self.parking))
						.expect("owned child can be detached");
				}
			}
		}

		self.refresh_tree();
	}

	fn delete(&mut self, id: NodeId) {
		let _suppressed = self.sink.suppress();

		if let Some(widget) = self.widgets.get_mut(id.index()).and_then(Option::take) {
			widget.destroy();
		}
	}

	fn presents_overlays(&self) -> bool {
		true
	}

	fn popovers_stay_put(&self) -> bool {
		true
	}

	fn scroll_bar_width(&self) -> f32 {
		let dpi = self.dpi.get();
		// SAFETY: A query that takes two numbers.
		let width = unsafe { GetSystemMetricsForDpi(SM_CXVSCROLL, dpi) };

		// Whole units: a part of one could round to a pixel more than there is
		// beside the bar, and bring up the one below the content.
		(width as f32 * 96.0 / dpi as f32).ceil()
	}

	fn text_measurer(&self) -> SharedTextMeasurer {
		Arc::new(WindowsTextMeasurer::new(self.dpi.get()))
	}

	fn set_dark_mode(&mut self, dark: bool) {
		let _suppressed = self.sink.suppress();
		self.dark = dark;

		for widget in self.widgets.iter().flatten() {
			widget.dark.set(dark);
			let props = widget.props.borrow().clone();
			widget.update_props(&props);
		}
	}
}

impl Drop for WindowsBackend {
	fn drop(&mut self) {
		let _suppressed = self.sink.suppress();

		for widget in self.widgets.iter().flatten() {
			widget.destroy();
		}

		self.widgets.clear();
		// SAFETY: All child windows are gone. The shared apartment releases COM
		// only after any in-flight native callback also releases its widget.
		unsafe {
			let _ = DestroyWindow(self.parking);
		}
	}
}

/// Leaves the keyboard with the window on screen when `group`, which is about
/// to go to the parking window, holds the control with focus. Windows would
/// send every key there too, where nobody sees what they do.
unsafe fn keep_keyboard(group: HWND) {
	// SAFETY: The caller owns the group, and the queries only read.
	unsafe {
		if IsChild(group, GetFocus()).as_bool() {
			let _ = SetFocus(Some(GetAncestor(group, GA_ROOT)));
		}
	}
}

/// Creates a widget's composition group, its frame, and the standard control
/// or scroll document its kind needs, parked until the widget is inserted.
fn create_windows(parking: HWND, kind: NativeKind) -> (HWND, HWND, Option<HWND>, Option<HWND>) {
	// SAFETY: All windows are created and owned on this backend's UI
	// thread.
	unsafe {
		let instance = GetModuleHandleW(None).expect("process module exists");
		let composition = CreateWindowExW(
			WS_EX_CONTROLPARENT,
			FRAME_CLASS,
			w!(""),
			WS_CHILD | WS_CLIPCHILDREN | WS_CLIPSIBLINGS,
			0,
			0,
			0,
			0,
			Some(parking),
			None,
			Some(instance.into()),
			None,
		)
		.expect("Windows could not create a native composition group");
		let frame = CreateWindowExW(
			WS_EX_CONTROLPARENT,
			FRAME_CLASS,
			w!(""),
			WS_CHILD | WS_CLIPCHILDREN | WS_CLIPSIBLINGS,
			0,
			0,
			0,
			0,
			Some(composition),
			None,
			Some(instance.into()),
			None,
		)
		.expect("Windows could not create a native frame");

		let class_and_style = match kind {
			NativeKind::Text | NativeKind::TextRun | NativeKind::RichText => {
				Some((w!("STATIC"), SS_LEFT.0 | SS_NOPREFIX.0))
			}
			NativeKind::Button => Some((BUTTON_CLASS, BS_PUSHBUTTON as u32)),
			// What it holds is in front of it. Without the clip the button
			// draws over that each time it changes its look.
			NativeKind::Pressable => Some((BUTTON_CLASS, BS_PUSHBUTTON as u32 | WS_CLIPSIBLINGS.0)),
			NativeKind::Switch => Some((w!("BUTTON"), BS_CHECKBOX as u32)),
			// The one that can also be half ticked.
			NativeKind::Checkbox => Some((w!("BUTTON"), BS_3STATE as u32)),
			NativeKind::Radio => Some((w!("BUTTON"), BS_RADIOBUTTON as u32)),
			NativeKind::ColorPicker => Some((w!("BUTTON"), BS_OWNERDRAW as u32)),
			NativeKind::TextInput | NativeKind::NumberInput => {
				Some((w!("EDIT"), ES_AUTOHSCROLL as u32))
			}
			NativeKind::PasswordInput => Some((w!("EDIT"), (ES_AUTOHSCROLL | ES_PASSWORD) as u32)),
			// A multi-line edit wraps at its width, scrolls vertically, and
			// keeps Enter for a new line.
			NativeKind::TextArea => Some((
				w!("EDIT"),
				(ES_MULTILINE | ES_AUTOVSCROLL | ES_WANTRETURN) as u32 | WS_VSCROLL.0,
			)),
			NativeKind::Slider => Some((TRACKBAR_CLASSW, TBS_HORZ | TBS_NOTICKS)),
			NativeKind::Select => Some((
				w!("COMBOBOX"),
				(CBS_DROPDOWNLIST | CBS_OWNERDRAWFIXED | CBS_HASSTRINGS) as u32 | WS_VSCROLL.0,
			)),
			NativeKind::LinearProgressIndicator => Some((PROGRESS_CLASSW, PBS_SMOOTH)),
			_ => None,
		};

		let control = class_and_style.map(|(class, style)| {
			let tab = if matches!(
				kind,
				NativeKind::Text
					| NativeKind::TextRun
					| NativeKind::RichText
					| NativeKind::LinearProgressIndicator
			) {
				WINDOW_STYLE::default()
			} else {
				WS_TABSTOP
			};
			CreateWindowExW(
				WINDOW_EX_STYLE::default(),
				class,
				w!(""),
				WS_CHILD | WS_VISIBLE | tab | WINDOW_STYLE(style),
				0,
				0,
				0,
				0,
				Some(frame),
				None,
				Some(instance.into()),
				None,
			)
			.expect("Windows could not create a standard native control")
		});

		if kind == NativeKind::Slider {
			let control = control.expect("slider has a trackbar");
			SendMessageW(control, TBM_SETRANGEMIN, Some(WPARAM(0)), Some(LPARAM(0)));
			SendMessageW(
				control,
				TBM_SETRANGEMAX,
				Some(WPARAM(1)),
				Some(LPARAM(SLIDER_TICKS as isize)),
			);
		}

		let document = (kind == NativeKind::ScrollView).then(|| {
			CreateWindowExW(
				WS_EX_CONTROLPARENT,
				FRAME_CLASS,
				w!(""),
				WS_CHILD | WS_VISIBLE | WS_CLIPCHILDREN | WS_CLIPSIBLINGS,
				0,
				0,
				0,
				0,
				Some(frame),
				None,
				Some(instance.into()),
				None,
			)
			.expect("Windows could not create a scroll document")
		});
		(composition, frame, control, document)
	}
}

/// Aligns an edit control's text by physical side and sets its placeholder
/// cue banner.
fn update_input(control: HWND, props: &NativeProps, rtl: bool, controlled_text_view: bool) {
	let alignment =
		match (props.text_align.unwrap_or_default(), rtl) {
			(leptoskit_native::TextAlign::Start, false)
			| (leptoskit_native::TextAlign::End, true) => ES_LEFT,
			(leptoskit_native::TextAlign::Center, _) => ES_CENTER,
			(leptoskit_native::TextAlign::End, false)
			| (leptoskit_native::TextAlign::Start, true) => ES_RIGHT,
		};
	// SAFETY: The edit control is live, and the cue banner text outlives its
	// synchronous message.
	unsafe {
		let style = GetWindowLongW(control, GWL_STYLE);
		SetWindowLongW(
			control,
			GWL_STYLE,
			(style & !(ES_CENTER | ES_RIGHT)) | alignment,
		);
		SendMessageW(
			control,
			EM_SETCUEBANNER,
			Some(WPARAM(1)),
			Some(LPARAM(
				wide(props.placeholder.as_deref().unwrap_or("")).as_ptr() as isize,
			)),
		);
		// A controlled TextView keeps the native EDIT permanently read-only
		// and unlimited so proposals never mutate or truncate in place.
		let read_only = controlled_text_view || props.read_only == Some(true);
		SendMessageW(
			control,
			EM_SETREADONLY,
			Some(WPARAM(usize::from(read_only))),
			None,
		);
		let limit = if controlled_text_view {
			0
		} else {
			props.max_length.unwrap_or(0)
		};
		SendMessageW(control, EM_LIMITTEXT, Some(WPARAM(limit)), None);
	}
}

/// Whether the kind draws a picture rather than holding other widgets.
pub(crate) fn is_picture(kind: NativeKind) -> bool {
	matches!(
		kind,
		NativeKind::Image
			| NativeKind::Vector
			| NativeKind::Rive
			| NativeKind::Scene3d
			| NativeKind::Canvas
			| NativeKind::Video
			| NativeKind::Camera
			| NativeKind::Map
			| NativeKind::LivePhoto
	)
}

/// The MSAA role a frame without a standard control announces: its explicit
/// ARIA role, or a default for its kind.
fn msaa_role(role: Option<Role>, kind: NativeKind) -> u32 {
	match role {
		Some(Role::Button | Role::MenuItem | Role::Tab | Role::TreeItem) => ROLE_SYSTEM_PUSHBUTTON,
		Some(Role::Checkbox | Role::MenuItemCheckbox | Role::Switch) => ROLE_SYSTEM_CHECKBUTTON,
		Some(Role::Radio | Role::MenuItemRadio) => ROLE_SYSTEM_RADIOBUTTON,
		Some(Role::Link) => ROLE_SYSTEM_LINK,
		Some(Role::List | Role::ListBox) => ROLE_SYSTEM_LIST,
		Some(Role::ListItem) => ROLE_SYSTEM_LISTITEM,
		Some(Role::Menu) => ROLE_SYSTEM_MENUPOPUP,
		Some(Role::MenuBar) => ROLE_SYSTEM_MENUBAR,
		Some(Role::Toolbar) => ROLE_SYSTEM_TOOLBAR,
		Some(Role::Alert) => ROLE_SYSTEM_ALERT,
		Some(Role::Dialog | Role::AlertDialog) => ROLE_SYSTEM_DIALOG,
		Some(Role::Table | Role::Grid | Role::TreeGrid) => ROLE_SYSTEM_TABLE,
		Some(Role::Row) => ROLE_SYSTEM_ROW,
		Some(Role::Cell | Role::GridCell) => ROLE_SYSTEM_CELL,
		Some(Role::ColumnHeader | Role::RowHeader) => ROLE_SYSTEM_COLUMNHEADER,
		Some(Role::Separator) => ROLE_SYSTEM_SEPARATOR,
		Some(Role::SpinButton) => ROLE_SYSTEM_SPINBUTTON,
		Some(Role::ComboBox) => ROLE_SYSTEM_COMBOBOX,
		Some(Role::ScrollBar) => ROLE_SYSTEM_SCROLLBAR,
		Some(Role::ProgressBar | Role::Meter) => ROLE_SYSTEM_PROGRESSBAR,
		Some(Role::Heading | Role::Paragraph | Role::Term | Role::Definition) => {
			ROLE_SYSTEM_STATICTEXT
		}
		Some(Role::Img) => ROLE_SYSTEM_GRAPHIC,
		_ => match kind {
			kind if is_picture(kind) => ROLE_SYSTEM_GRAPHIC,
			NativeKind::ActivityIndicator => ROLE_SYSTEM_ANIMATION,
			_ => ROLE_SYSTEM_GROUPING,
		},
	}
}

/// MSAA role and state annotations must be `VT_I4`. The `windows` crate
/// declares those constants as `u32`, whose `VARIANT` is `VT_UI4`, which
/// `IAccPropServices` rejects with `E_INVALIDARG`.
fn msaa_i4(value: u32) -> VARIANT {
	VARIANT::from(i32::try_from(value).expect("MSAA roles and states fit in VT_I4"))
}

pub(crate) fn wide(text: &str) -> Vec<u16> {
	text.encode_utf16().chain(Some(0)).collect()
}

/// A value as an edit control holds it: a multi-line edit breaks lines with
/// a carriage return and a line feed, where the shared value uses a line
/// feed alone.
pub(crate) fn native_lines(kind: NativeKind, value: &str) -> std::borrow::Cow<'_, str> {
	if kind == NativeKind::TextArea && value.contains('\n') {
		std::borrow::Cow::Owned(value.replace("\r\n", "\n").replace('\n', "\r\n"))
	} else {
		std::borrow::Cow::Borrowed(value)
	}
}

/// An edit control's text as the shared value: a `TextArea`'s line breaks
/// become single line feeds again.
pub(crate) fn edit_text(kind: NativeKind, hwnd: HWND) -> String {
	let text = window_text(hwnd);

	if kind == NativeKind::TextArea {
		text.replace("\r\n", "\n")
	} else {
		text
	}
}

pub(crate) fn window_text(hwnd: HWND) -> String {
	// SAFETY: The owned edit window writes at most the supplied buffer length.
	unsafe {
		let mut value = vec![0; GetWindowTextLengthW(hwnd).max(0) as usize + 1];
		let length = GetWindowTextW(hwnd, &mut value).max(0) as usize;
		String::from_utf16_lossy(&value[..length])
	}
}

fn load_image(source: &str) -> Result<image::RgbaImage, String> {
	// `asset://` names a file in the `assets` folder beside the executable,
	// which `leptoskit build` fills from the app's own.
	if let Some(loaded) = leptoskit_native::asset::load_bundled(source, |path| {
		image::open(path).ok().map(image::DynamicImage::into_rgba8)
	}) {
		return loaded.ok_or_else(|| format!("{source} is not among the app's assets"));
	}

	let path = if source.starts_with("file:") {
		let mut path = vec![0_u16; 32_768];
		let mut length = path.len() as u32;
		// SAFETY: Windows decodes percent escapes, drive paths, and UNC file
		// URLs into a bounded native path buffer without accessing the file.
		unsafe {
			windows::Win32::UI::Shell::PathCreateFromUrlW(
				PCWSTR(wide(source).as_ptr()),
				windows::core::PWSTR(path.as_mut_ptr()),
				&raw mut length,
				0,
			)
		}
		.map_err(|_| "invalid local file URL".to_owned())?;
		path.truncate(
			path.iter()
				.position(|value| *value == 0)
				.unwrap_or(length as usize),
		);
		std::path::PathBuf::from(std::ffi::OsString::from_wide(&path))
	} else {
		if source.contains("://") {
			return Err("image source must be a local file".to_owned());
		}

		std::path::PathBuf::from(source)
	};

	image::open(path)
		.map(image::DynamicImage::into_rgba8)
		.map_err(|_| "image could not be read or decoded".to_owned())
}
