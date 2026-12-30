//! Opt-in controlled Win32 `TextView` attached to an existing `TextArea`
//! `EDIT` control.

pub(crate) mod model;

use std::cell::Cell;
use std::cell::OnceCell;
use std::cell::RefCell;
use std::rc::Rc;
use std::rc::Weak;
use std::sync::Arc;

use leptoskit_native::NativeKind;
use leptoskit_yoga::NodeId;
use windows::Win32::Foundation::HANDLE;
use windows::Win32::Foundation::HGLOBAL;
use windows::Win32::Foundation::HWND;
use windows::Win32::Foundation::LPARAM;
use windows::Win32::Foundation::LRESULT;
use windows::Win32::Foundation::POINT;
use windows::Win32::Foundation::WPARAM;
use windows::Win32::System::DataExchange::CloseClipboard;
use windows::Win32::System::DataExchange::GetClipboardData;
use windows::Win32::System::DataExchange::GetClipboardSequenceNumber;
use windows::Win32::System::DataExchange::OpenClipboard;
use windows::Win32::System::Memory::GlobalLock;
use windows::Win32::System::Memory::GlobalSize;
use windows::Win32::System::Memory::GlobalUnlock;
use windows::Win32::System::SystemServices::MK_LBUTTON;
use windows::Win32::UI::Controls::EM_EMPTYUNDOBUFFER;
use windows::Win32::UI::Controls::EM_GETSEL;
use windows::Win32::UI::Controls::EM_LIMITTEXT;
use windows::Win32::UI::Controls::EM_POSFROMCHAR;
use windows::Win32::UI::Controls::EM_REPLACESEL;
use windows::Win32::UI::Controls::EM_SETHANDLE;
use windows::Win32::UI::Controls::EM_SETREADONLY;
use windows::Win32::UI::Controls::EM_SETSEL;
use windows::Win32::UI::Controls::EM_UNDO;
use windows::Win32::UI::Input::Ime::GCS_RESULTSTR;
use windows::Win32::UI::Input::Ime::HIMC;
use windows::Win32::UI::Input::Ime::ImmAssociateContext;
use windows::Win32::UI::Input::Ime::ImmGetCompositionStringW;
use windows::Win32::UI::Input::Ime::ImmGetContext;
use windows::Win32::UI::Input::Ime::ImmReleaseContext;
use windows::Win32::UI::Input::KeyboardAndMouse::GetFocus;
use windows::Win32::UI::Input::KeyboardAndMouse::GetKeyState;
use windows::Win32::UI::Input::KeyboardAndMouse::VK_A;
use windows::Win32::UI::Input::KeyboardAndMouse::VK_BACK;
use windows::Win32::UI::Input::KeyboardAndMouse::VK_CONTROL;
use windows::Win32::UI::Input::KeyboardAndMouse::VK_DELETE;
use windows::Win32::UI::Input::KeyboardAndMouse::VK_DOWN;
use windows::Win32::UI::Input::KeyboardAndMouse::VK_END;
use windows::Win32::UI::Input::KeyboardAndMouse::VK_HOME;
use windows::Win32::UI::Input::KeyboardAndMouse::VK_INSERT;
use windows::Win32::UI::Input::KeyboardAndMouse::VK_LEFT;
use windows::Win32::UI::Input::KeyboardAndMouse::VK_MENU;
use windows::Win32::UI::Input::KeyboardAndMouse::VK_NEXT;
use windows::Win32::UI::Input::KeyboardAndMouse::VK_PRIOR;
use windows::Win32::UI::Input::KeyboardAndMouse::VK_RETURN;
use windows::Win32::UI::Input::KeyboardAndMouse::VK_RIGHT;
use windows::Win32::UI::Input::KeyboardAndMouse::VK_SHIFT;
use windows::Win32::UI::Input::KeyboardAndMouse::VK_TAB;
use windows::Win32::UI::Input::KeyboardAndMouse::VK_UP;
use windows::Win32::UI::Input::KeyboardAndMouse::VK_V;
use windows::Win32::UI::Input::KeyboardAndMouse::VK_X;
use windows::Win32::UI::Shell::DefSubclassProc;
use windows::Win32::UI::WindowsAndMessaging::DLGC_WANTALLKEYS;
use windows::Win32::UI::WindowsAndMessaging::DLGC_WANTTAB;
use windows::Win32::UI::WindowsAndMessaging::GetCaretPos;
use windows::Win32::UI::WindowsAndMessaging::GetWindowTextLengthW;
use windows::Win32::UI::WindowsAndMessaging::GetWindowTextW;
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;
use windows::Win32::UI::WindowsAndMessaging::SendMessageW;
use windows::Win32::UI::WindowsAndMessaging::SetWindowTextW;
use windows::Win32::UI::WindowsAndMessaging::WM_CHAR;
use windows::Win32::UI::WindowsAndMessaging::WM_CLEAR;
use windows::Win32::UI::WindowsAndMessaging::WM_CONTEXTMENU;
use windows::Win32::UI::WindowsAndMessaging::WM_CUT;
use windows::Win32::UI::WindowsAndMessaging::WM_DROPFILES;
use windows::Win32::UI::WindowsAndMessaging::WM_IME_CHAR;
use windows::Win32::UI::WindowsAndMessaging::WM_IME_COMPOSITION;
use windows::Win32::UI::WindowsAndMessaging::WM_IME_ENDCOMPOSITION;
use windows::Win32::UI::WindowsAndMessaging::WM_IME_STARTCOMPOSITION;
use windows::Win32::UI::WindowsAndMessaging::WM_KEYDOWN;
use windows::Win32::UI::WindowsAndMessaging::WM_KILLFOCUS;
use windows::Win32::UI::WindowsAndMessaging::WM_LBUTTONDBLCLK;
use windows::Win32::UI::WindowsAndMessaging::WM_LBUTTONDOWN;
use windows::Win32::UI::WindowsAndMessaging::WM_LBUTTONUP;
use windows::Win32::UI::WindowsAndMessaging::WM_MOUSEMOVE;
use windows::Win32::UI::WindowsAndMessaging::WM_PASTE;
use windows::Win32::UI::WindowsAndMessaging::WM_SETFOCUS;
use windows::Win32::UI::WindowsAndMessaging::WM_SETTEXT;
use windows::Win32::UI::WindowsAndMessaging::WM_UNDO;
use windows::Win32::UI::WindowsAndMessaging::WM_UNICHAR;
use windows::core::PCWSTR;

pub use model::BulkTextError;
pub use model::BulkTextSource;
use model::EditEpoch;
pub use model::MAX_TEXT_VIEW_UTF16_UNITS;
use model::PendingQueue;
use model::SelectionHint;
use model::SurrogateBuffer;
pub use model::TextSelection;
pub use model::TextViewBinding;
pub use model::TextViewConfig;
pub use model::TextViewError;
pub use model::TextViewImeMode;
pub use model::Utf16Count;
use model::resolve_directed_selection;
use model::selection_from_em_setsel;
use model::validate_selection;
use model::validate_snapshot;

use crate::backend::Widget;
use crate::backend::WindowsBackend;

/// Windows clipboard Unicode text format (`CF_UNICODETEXT`).
const CF_UNICODETEXT: u32 = 13;

/// Private posted message used to deliver queued edit intents asynchronously
/// on the UI thread after binding their epoch and selection.
const DELIVER_TEXT_VIEW_INTENT: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 2;

/// Listener invoked for each valid edit intent proposed by a [`TextView`].
pub type TextViewListener = Rc<dyn Fn(&TextEditIntent)>;

/// Deferred, bounded UTF-16 payload for clipboard paste or IME commit intents.
#[derive(Clone, Debug)]
pub struct BulkText {
	source: BulkTextSource,
	count: Utf16Count,
	origin: BulkOrigin,
	cached: Rc<OnceCell<Arc<[u16]>>>,
}

#[derive(Clone, Debug)]
enum BulkOrigin {
	Clipboard { hwnd: HWND, sequence: u32 },
	ImeBuffered,
	ImeOverflow { host_limit: usize },
}

impl BulkText {
	/// Where the payload originated.
	pub const fn source(&self) -> BulkTextSource {
		self.source
	}

	/// Exact or lower-bound UTF-16 code unit count measured without copying
	/// an oversized payload.
	pub const fn utf16_count(&self) -> Utf16Count {
		self.count
	}

	/// Acquires the payload as UTF-16 code units, enforcing `max_units` before
	/// allocating or re-opening the clipboard.
	pub fn acquire(&self, max_units: usize) -> Result<Arc<[u16]>, BulkTextError> {
		if self.count.exceeds(max_units) {
			return Err(BulkTextError::LimitExceeded {
				count: self.count,
				limit: max_units,
			});
		}

		if let Some(cached) = self.cached.get() {
			return Ok(Arc::clone(cached));
		}

		match self.origin {
			BulkOrigin::Clipboard { hwnd, sequence } => {
				let data = read_clipboard_utf16(hwnd, sequence, max_units)?;
				let _ = self.cached.set(Arc::clone(&data));
				Ok(data)
			}
			BulkOrigin::ImeOverflow { host_limit } => Err(BulkTextError::LimitExceeded {
				count: self.count,
				limit: host_limit.min(max_units),
			}),
			BulkOrigin::ImeBuffered => Err(BulkTextError::LimitExceeded {
				count: self.count,
				limit: max_units,
			}),
		}
	}

	fn from_ime_units(units: Arc<[u16]>) -> Self {
		let count = Utf16Count::Exact(units.len());
		let cached = OnceCell::new();
		let _ = cached.set(units);
		Self {
			source: BulkTextSource::ImeCommit,
			count,
			origin: BulkOrigin::ImeBuffered,
			cached: Rc::new(cached),
		}
	}

	fn from_ime_overflow(exact_units: usize, host_limit: usize) -> Self {
		Self {
			source: BulkTextSource::ImeCommit,
			count: Utf16Count::Exact(exact_units),
			origin: BulkOrigin::ImeOverflow { host_limit },
			cached: Rc::new(OnceCell::new()),
		}
	}
}

/// Kind of edit proposed by the user to a controlled [`TextView`].
#[derive(Clone, Debug)]
pub enum TextEditKind {
	/// Insert one or more UTF-16 code units at the current selection.
	InsertText(Arc<[u16]>),
	/// Insert a line break at the current selection.
	InsertLineBreak,
	/// Delete backward (Backspace).
	DeleteBackward,
	/// Delete forward (Delete).
	DeleteForward,
	/// Delete the active selection (`WM_CLEAR`).
	DeleteSelection,
	/// Cut the active selection.
	Cut,
	/// Paste deferred clipboard UTF-16 text.
	Paste(BulkText),
	/// Commit finalized IME UTF-16 text.
	ImeCommit(BulkText),
}

/// A single edit intent bound to the view's binding token, revision, and
/// directed selection at the time the native input arrived.
#[derive(Clone, Debug)]
pub struct TextEditIntent {
	node: NodeId,
	binding: TextViewBinding,
	revision: u64,
	selection: TextSelection,
	kind: TextEditKind,
}

impl TextEditIntent {
	/// Node ID of the underlying `TextArea`.
	pub const fn node(&self) -> NodeId {
		self.node
	}

	/// Binding token that was active when this input arrived.
	pub const fn binding(&self) -> TextViewBinding {
		self.binding
	}

	/// Document revision that was active when this input arrived.
	pub const fn revision(&self) -> u64 {
		self.revision
	}

	/// Directed selection in UTF-16 offsets when this input arrived.
	pub const fn selection(&self) -> TextSelection {
		self.selection
	}

	/// The proposed edit operation.
	pub const fn kind(&self) -> &TextEditKind {
		&self.kind
	}
}

struct ActiveCallbackGuard(Rc<TextViewState>);

impl ActiveCallbackGuard {
	fn enter(state: &Rc<TextViewState>) -> Self {
		state.active_callbacks.set(state.active_callbacks.get() + 1);
		Self(Rc::clone(state))
	}
}

impl Drop for ActiveCallbackGuard {
	fn drop(&mut self) {
		self.0
			.active_callbacks
			.set(self.0.active_callbacks.get().saturating_sub(1));
	}
}

struct PublishingGuard<'a>(&'a Cell<usize>);

impl<'a> PublishingGuard<'a> {
	fn enter(counter: &'a Cell<usize>) -> Self {
		counter.set(counter.get() + 1);
		Self(counter)
	}
}

impl Drop for PublishingGuard<'_> {
	fn drop(&mut self) {
		self.0.set(self.0.get().saturating_sub(1));
	}
}

pub(crate) struct TextViewState {
	widget: Weak<Widget>,
	node: NodeId,
	control: HWND,
	config: TextViewConfig,
	listener: RefCell<Option<TextViewListener>>,
	binding: Cell<TextViewBinding>,
	revision: Cell<u64>,
	selection_epoch: Cell<u64>,
	focus_epoch: Cell<u64>,
	selection: Cell<TextSelection>,
	pending: RefCell<PendingQueue<TextEditKind>>,
	surrogate: RefCell<SurrogateBuffer>,
	publishing: Cell<usize>,
	detached: Cell<bool>,
	destroyed: Cell<bool>,
	active_callbacks: Cell<usize>,
	saved_ime: Cell<Option<HIMC>>,
}

impl TextViewState {
	fn epoch(&self) -> EditEpoch {
		EditEpoch {
			binding: self.binding.get(),
			revision: self.revision.get(),
			selection_epoch: self.selection_epoch.get(),
			focus_epoch: self.focus_epoch.get(),
		}
	}

	fn is_live(&self) -> bool {
		!self.detached.get()
			&& !self.destroyed.get()
			&& self
				.widget
				.upgrade()
				.is_some_and(|w| w.alive.get() && w.control_alive.get())
	}

	fn is_publishing(&self) -> bool {
		self.publishing.get() != 0
	}

	fn revoke_pending(&self) {
		self.pending.borrow_mut().revoke_all();
	}

	fn bump_selection_epoch(&self, next: TextSelection) {
		if self.selection.replace(next) != next {
			self.selection_epoch
				.set(self.selection_epoch.get().wrapping_add(1));
			self.revoke_pending();
		}
	}

	fn bump_focus_epoch(&self) {
		self.surrogate.borrow_mut().clear();
		self.focus_epoch.set(self.focus_epoch.get().wrapping_add(1));
		self.revoke_pending();
	}

	fn queue_intent(&self, kind: TextEditKind) {
		if !self.is_live() {
			return;
		}

		let selection = self.sync_selection(SelectionHint::Unknown);
		let epoch = self.epoch();
		self.pending.borrow_mut().push(epoch, selection, kind);
		// SAFETY: `self.control` is a live EDIT HWND on this UI thread.
		unsafe {
			let _ = PostMessageW(
				Some(self.control),
				DELIVER_TEXT_VIEW_INTENT,
				WPARAM(0),
				LPARAM(0),
			);
		}
	}

	fn resolve_current_selection(
		&self,
		prev: TextSelection,
		range: (u32, u32),
		hint: SelectionHint,
	) -> TextSelection {
		if matches!(hint, SelectionHint::Unknown) && (prev.start(), prev.end()) == range {
			return prev;
		}

		let hint = if matches!(hint, SelectionHint::Unknown)
			&& range.0 != range.1
			&& prev.anchor != range.0
			&& prev.anchor != range.1
		{
			caret_side_hint(self.control, range)
		} else {
			hint
		};
		resolve_directed_selection(prev, range, hint)
	}

	fn sync_selection(&self, hint: SelectionHint) -> TextSelection {
		let range = read_em_getsel(self.control);
		let prev = self.selection.get();
		let next = self.resolve_current_selection(prev, range, hint);
		self.selection.set(next);
		next
	}

	fn sync_selection_after_input(&self, hint: SelectionHint) {
		let prev = self.selection.get();
		let range = read_em_getsel(self.control);
		let next = self.resolve_current_selection(prev, range, hint);

		if next != prev {
			self.bump_selection_epoch(next);
		}
	}

	fn deliver_next(self: &Rc<Self>) {
		if !self.is_live() {
			self.revoke_pending();
			return;
		}

		let live_range = read_em_getsel(self.control);
		let current_selection = self.selection.get();

		if current_selection.start() != live_range.0 || current_selection.end() != live_range.1 {
			self.revoke_pending();
			return;
		}

		let current_epoch = self.epoch();
		let popped = self
			.pending
			.borrow_mut()
			.pop_valid(current_epoch, current_selection);

		let Some((epoch, selection, kind)) = popped else {
			return;
		};

		let listener = self.listener.borrow().clone();

		if let Some(listener) = listener {
			let intent = TextEditIntent {
				node: self.node,
				binding: epoch.binding,
				revision: epoch.revision,
				selection,
				kind,
			};
			let _guard = ActiveCallbackGuard::enter(self);
			listener(&intent);
		}
	}

	fn restore_ime(&self) {
		if let Some(saved) = self.saved_ime.take()
			&& self.widget.upgrade().is_some_and(|w| w.control_alive.get())
		{
			// SAFETY: `self.control` is still live and `saved` was returned by
			// `ImmAssociateContext` on this window.
			unsafe {
				let _ = ImmAssociateContext(self.control, saved);
			}
		}
	}

	pub(crate) fn retire_on_destroy(&self) {
		self.destroyed.set(true);
		self.revoke_pending();
		self.surrogate.borrow_mut().clear();
		let _ = self.listener.take();
		self.saved_ime.take();
	}

	fn detach(&self) {
		if self.detached.replace(true) {
			return;
		}

		self.revoke_pending();
		self.surrogate.borrow_mut().clear();
		let _ = self.listener.take();
		self.restore_ime();

		if let Some(widget) = self.widget.upgrade() {
			if widget
				.text_view
				.borrow()
				.as_ref()
				.is_some_and(|tv| std::ptr::eq(Rc::as_ptr(tv), self))
			{
				let _ = widget.text_view.take();
			}

			if widget.alive.get() && widget.control_alive.get() {
				let read_only = widget.props.borrow().read_only == Some(true);
				// SAFETY: The EDIT control is alive and belongs to this thread.
				unsafe {
					SendMessageW(
						self.control,
						EM_SETREADONLY,
						Some(WPARAM(usize::from(read_only))),
						None,
					);
				}
			}
		}
	}

	fn callbacks_retired(&self) -> bool {
		(self.detached.get() || self.destroyed.get())
			&& self.listener.borrow().is_none()
			&& self.pending.borrow().is_empty()
			&& self.active_callbacks.get() == 0
	}

	fn apply_snapshot(&self, utf16: &[u16], selection: TextSelection) -> Result<(), TextViewError> {
		if !self.is_live() {
			return Err(TextViewError::Detached);
		}

		validate_snapshot(utf16, selection)?;

		let mut wide = Vec::with_capacity(utf16.len() + 1);
		wide.extend_from_slice(utf16);
		wide.push(0);

		let _publishing = PublishingGuard::enter(&self.publishing);
		// SAFETY: `wide` is NUL-terminated with no interior NULs and lives
		// across the synchronous `SetWindowTextW` call on this thread's live
		// EDIT control.
		unsafe {
			SetWindowTextW(self.control, PCWSTR(wide.as_ptr()))
				.expect("owned TextView control accepts validated UTF-16 text");
			SendMessageW(self.control, EM_EMPTYUNDOBUFFER, None, None);
			SendMessageW(
				self.control,
				EM_SETSEL,
				Some(WPARAM(selection.anchor as usize)),
				Some(LPARAM(selection.active as isize)),
			);
		}

		self.selection.set(selection);
		self.revision.set(self.revision.get().wrapping_add(1));
		self.selection_epoch
			.set(self.selection_epoch.get().wrapping_add(1));
		self.surrogate.borrow_mut().clear();
		self.revoke_pending();
		Ok(())
	}
}

/// Handle to an opt-in controlled Win32 `TextView` attached to a `TextArea`.
#[derive(Clone)]
pub struct TextView {
	state: Rc<TextViewState>,
}

impl std::fmt::Debug for TextView {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.debug_struct("TextView")
			.field("node", &self.state.node)
			.field("binding", &self.state.binding.get())
			.field("revision", &self.state.revision.get())
			.field("detached", &self.state.detached.get())
			.finish_non_exhaustive()
	}
}

impl TextView {
	/// Node ID of the attached `TextArea`.
	pub fn node(&self) -> NodeId {
		self.state.node
	}

	/// Current binding token (changes on every [`Self::rebind`]).
	pub fn binding(&self) -> TextViewBinding {
		self.state.binding.get()
	}

	/// Current monotonic document revision.
	pub fn revision(&self) -> u64 {
		self.state.revision.get()
	}

	/// Publishes an exact UTF-16 snapshot and directed selection without
	/// minting a new binding token.
	pub fn publish(&self, utf16: &[u16], selection: TextSelection) -> Result<(), TextViewError> {
		self.state.apply_snapshot(utf16, selection)
	}

	/// UTF-8 convenience wrapper around [`Self::publish`].
	pub fn publish_str(&self, text: &str, selection: TextSelection) -> Result<(), TextViewError> {
		let utf16 = text.encode_utf16().collect::<Vec<_>>();
		self.publish(&utf16, selection)
	}

	/// Publishes a snapshot, always mints a new [`TextViewBinding`], and
	/// revokes all pending edit intents even when text and selection match the
	/// previous snapshot.
	pub fn rebind(
		&self,
		utf16: &[u16],
		selection: TextSelection,
	) -> Result<TextViewBinding, TextViewError> {
		self.state.apply_snapshot(utf16, selection)?;
		let binding = TextViewBinding::next();
		self.state.binding.set(binding);
		self.state.revoke_pending();
		Ok(binding)
	}

	/// UTF-8 convenience wrapper around [`Self::rebind`].
	pub fn rebind_str(
		&self,
		text: &str,
		selection: TextSelection,
	) -> Result<TextViewBinding, TextViewError> {
		let utf16 = text.encode_utf16().collect::<Vec<_>>();
		self.rebind(&utf16, selection)
	}

	/// Sets the directed selection using full 32-bit UTF-16 offsets and revokes
	/// pending edit intents.
	pub fn set_selection(&self, selection: TextSelection) -> Result<(), TextViewError> {
		if !self.state.is_live() {
			return Err(TextViewError::Detached);
		}

		// SAFETY: `self.state.control` is a live EDIT control on this thread.
		let len = unsafe { GetWindowTextLengthW(self.state.control).max(0) as usize };
		validate_selection(selection, len)?;

		let _publishing = PublishingGuard::enter(&self.state.publishing);
		// SAFETY: Full 32-bit offsets are valid for this live EDIT control.
		unsafe {
			SendMessageW(
				self.state.control,
				EM_SETSEL,
				Some(WPARAM(selection.anchor as usize)),
				Some(LPARAM(selection.active as isize)),
			);
		}

		self.state.selection.set(selection);
		self.state
			.selection_epoch
			.set(self.state.selection_epoch.get().wrapping_add(1));
		self.state.revoke_pending();
		Ok(())
	}

	/// Returns the tracked directed full-width UTF-16 selection synchronized
	/// with `EM_GETSEL`.
	pub fn selection(&self) -> Result<TextSelection, TextViewError> {
		if !self.state.is_live() {
			return Err(TextViewError::Detached);
		}

		Ok(self.state.sync_selection(SelectionHint::Unknown))
	}

	/// Reads the raw native UTF-16 buffer without UTF-8 conversion or line
	/// ending normalization, rejecting payloads larger than `max_units` before
	/// allocating.
	pub fn read_utf16(&self, max_units: usize) -> Result<Vec<u16>, TextViewError> {
		if !self.state.is_live() {
			return Err(TextViewError::Detached);
		}

		// SAFETY: `GetWindowTextLengthW` queries length without allocating.
		let actual = unsafe { GetWindowTextLengthW(self.state.control).max(0) as usize };

		if actual > max_units {
			return Err(TextViewError::ReadbackLimitExceeded {
				actual,
				limit: max_units,
			});
		}

		let mut buffer = vec![0_u16; actual + 1];
		// SAFETY: `buffer` has space for `actual` UTF-16 units plus the NUL
		// terminator on this live EDIT control.
		let written = unsafe { GetWindowTextW(self.state.control, &mut buffer).max(0) as usize };
		buffer.truncate(written.min(actual));
		Ok(buffer)
	}

	/// Whether queued edit intents remain pending delivery.
	pub fn has_pending_edits(&self) -> bool {
		!self.state.pending.borrow().is_empty()
	}

	/// Deterministically discards all pending edit intents.
	pub fn revoke_pending_edits(&self) {
		self.state.revoke_pending();
	}

	/// Detaches the controller, drops its listener, revokes pending edits, and
	/// restores the control's prior IME context and `read_only` state.
	pub fn detach(&self) {
		self.state.detach();
	}

	/// Whether this view is detached or destroyed, its listener has been
	/// dropped, its pending queue is empty, and no callback is active.
	pub fn callbacks_retired(&self) -> bool {
		self.state.callbacks_retired()
	}
}

impl WindowsBackend {
	/// Attaches an opt-in controlled [`TextView`] to a live `TextArea` widget.
	pub fn attach_text_view(
		&self,
		node: NodeId,
		config: TextViewConfig,
		listener: TextViewListener,
	) -> Result<TextView, TextViewError> {
		let widget = self.widget(node).ok_or(TextViewError::NotATextArea)?;

		if widget.kind != NativeKind::TextArea || !widget.alive.get() || !widget.control_alive.get()
		{
			return Err(TextViewError::NotATextArea);
		}

		let control = widget.control.ok_or(TextViewError::NotATextArea)?;

		if widget.text_view.borrow().is_some() {
			return Err(TextViewError::AlreadyAttached);
		}

		let saved_ime = if config.ime == TextViewImeMode::Disabled {
			// SAFETY: Disables native IME composition on this live EDIT window.
			Some(unsafe { ImmAssociateContext(control, HIMC::default()) })
		} else {
			None
		};

		let state = Rc::new(TextViewState {
			widget: Rc::downgrade(widget),
			node,
			control,
			config,
			listener: RefCell::new(Some(listener)),
			binding: Cell::new(TextViewBinding::next()),
			revision: Cell::new(0),
			selection_epoch: Cell::new(0),
			focus_epoch: Cell::new(0),
			selection: Cell::new(TextSelection::caret(0)),
			pending: RefCell::new(PendingQueue::new()),
			surrogate: RefCell::new(SurrogateBuffer::new()),
			publishing: Cell::new(0),
			detached: Cell::new(false),
			destroyed: Cell::new(false),
			active_callbacks: Cell::new(0),
			saved_ime: Cell::new(saved_ime),
		});

		{
			let _publishing = PublishingGuard::enter(&state.publishing);
			// SAFETY: Put the live EDIT control into read-only mode, remove
			// the default 32 KiB text cap, and clear its native undo stack.
			unsafe {
				SendMessageW(control, EM_SETREADONLY, Some(WPARAM(1)), None);
				SendMessageW(control, EM_LIMITTEXT, Some(WPARAM(0)), None);
				SendMessageW(control, EM_EMPTYUNDOBUFFER, None, None);
			}
		}

		state.sync_selection(SelectionHint::Unknown);
		*widget.text_view.borrow_mut() = Some(Rc::clone(&state));
		Ok(TextView { state })
	}
}

/// Adjusts `WM_GETDLGCODE` flags for an attached `TextView`.
pub(crate) fn wanted_keys(state: &TextViewState, wparam: WPARAM, wanted: isize) -> isize {
	if state.config.capture_tab && wparam.0 == usize::from(VK_TAB.0) {
		return wanted | (DLGC_WANTTAB | DLGC_WANTALLKEYS) as isize;
	}

	wanted
}

/// Handles subclassed `EDIT` control messages for an attached `TextView`.
/// Returns `Some(result)` when the message is completely handled.
pub(crate) fn control_message(
	state: &Rc<TextViewState>,
	hwnd: HWND,
	message: u32,
	wparam: WPARAM,
	lparam: LPARAM,
) -> Option<LRESULT> {
	if !state.is_live() {
		return None;
	}

	match message {
		DELIVER_TEXT_VIEW_INTENT => {
			state.deliver_next();
			Some(LRESULT(0))
		}

		// Block external mutation, undo, handle replacement, drop, context menu,
		// and `WM_UNICHAR` unless we are explicitly inside `publish`/`rebind`.
		WM_SETTEXT | EM_REPLACESEL | WM_UNDO | EM_UNDO | EM_SETHANDLE | EM_SETREADONLY
		| WM_DROPFILES | WM_CONTEXTMENU | WM_UNICHAR
			if !state.is_publishing() =>
		{
			Some(LRESULT(0))
		}

		// Allow normal focus handling and `NativeEvent::Focus`/`Blur` to run,
		// while revoking any stale pending edits and clearing partial surrogates.
		WM_SETFOCUS | WM_KILLFOCUS => {
			state.bump_focus_epoch();
			None
		}

		EM_SETSEL if !state.is_publishing() => {
			// SAFETY: Query text length before letting DefSubclassProc apply.
			let text_len = unsafe { GetWindowTextLengthW(hwnd).max(0) as u32 };
			let expected =
				selection_from_em_setsel(wparam.0, lparam.0, text_len, state.selection.get());
			// SAFETY: Forward untouched EM_SETSEL to the EDIT control.
			let result = unsafe { DefSubclassProc(hwnd, message, wparam, lparam) };
			state.bump_selection_epoch(expected);
			Some(result)
		}

		WM_KEYDOWN => handle_keydown(state, hwnd, wparam, lparam),

		WM_CHAR => handle_char(state, wparam),

		WM_PASTE => {
			if state.config.allow_paste
				&& let Some(bulk) = inspect_clipboard(hwnd, state.config.max_bulk_utf16_units)
			{
				state.queue_intent(TextEditKind::Paste(bulk));
			}

			Some(LRESULT(0))
		}

		WM_CUT => {
			if state.config.allow_cut {
				state.queue_intent(TextEditKind::Cut);
			}

			Some(LRESULT(0))
		}

		WM_CLEAR => {
			if state.config.allow_clear {
				state.queue_intent(TextEditKind::DeleteSelection);
			}

			Some(LRESULT(0))
		}

		WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | WM_LBUTTONUP => {
			// SAFETY: Let the EDIT control update its native selection first.
			let result = unsafe { DefSubclassProc(hwnd, message, wparam, lparam) };
			state.sync_selection_after_input(SelectionHint::Unknown);
			Some(result)
		}

		WM_MOUSEMOVE if (wparam.0 as u32 & MK_LBUTTON.0) != 0 => {
			// SAFETY: Let drag selection proceed natively.
			let result = unsafe { DefSubclassProc(hwnd, message, wparam, lparam) };
			state.sync_selection_after_input(SelectionHint::Unknown);
			Some(result)
		}

		WM_IME_STARTCOMPOSITION | WM_IME_ENDCOMPOSITION => Some(LRESULT(0)),

		WM_IME_COMPOSITION => {
			if state.config.ime == TextViewImeMode::CommitOnly
				&& (lparam.0 as u32 & GCS_RESULTSTR.0) != 0
				&& let Some(bulk) = read_ime_result(hwnd, state.config.max_bulk_utf16_units)
			{
				state.queue_intent(TextEditKind::ImeCommit(bulk));
			}

			Some(LRESULT(0))
		}

		WM_IME_CHAR => {
			if state.config.ime == TextViewImeMode::CommitOnly {
				let decoded = state.surrogate.borrow_mut().push(wparam.0 as u16);

				if let Some(decoded) = decoded {
					let units: Arc<[u16]> = Arc::from(decoded.as_slice());
					state.queue_intent(TextEditKind::ImeCommit(BulkText::from_ime_units(units)));
				}
			}

			Some(LRESULT(0))
		}

		_ => None,
	}
}

fn handle_keydown(
	state: &Rc<TextViewState>,
	hwnd: HWND,
	wparam: WPARAM,
	lparam: LPARAM,
) -> Option<LRESULT> {
	let key = wparam.0 as u16;
	let ctrl = key_down(VK_CONTROL);
	let shift = key_down(VK_SHIFT);
	let alt = key_down(VK_MENU);

	if ctrl && !alt && key == VK_A.0 {
		// SAFETY: Read full text length and select all natively.
		let len = unsafe { GetWindowTextLengthW(hwnd).max(0) as u32 };
		let _publishing = PublishingGuard::enter(&state.publishing);
		// SAFETY: `hwnd` is a live EDIT control.
		unsafe {
			SendMessageW(hwnd, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(len as isize)));
		}
		state.bump_selection_epoch(TextSelection::new(0, len));
		return Some(LRESULT(0));
	}

	// Shift+Delete or Ctrl+X -> Cut.
	if (shift && !ctrl && !alt && key == VK_DELETE.0) || (ctrl && !alt && !shift && key == VK_X.0) {
		if state.config.allow_cut {
			state.queue_intent(TextEditKind::Cut);
		}

		return Some(LRESULT(0));
	}

	// Shift+Insert or Ctrl+V -> Paste.
	if (shift && !ctrl && !alt && key == VK_INSERT.0) || (ctrl && !alt && !shift && key == VK_V.0) {
		if state.config.allow_paste
			&& let Some(bulk) = inspect_clipboard(hwnd, state.config.max_bulk_utf16_units)
		{
			state.queue_intent(TextEditKind::Paste(bulk));
		}

		return Some(LRESULT(0));
	}

	// Plain Delete -> DeleteForward.
	if !ctrl && !alt && !shift && key == VK_DELETE.0 {
		state.queue_intent(TextEditKind::DeleteForward);
		return Some(LRESULT(0));
	}

	// Swallowed here; emitted on WM_CHAR to avoid double-firing.
	if !ctrl && !alt && (key == VK_BACK.0 || key == VK_RETURN.0) {
		return Some(LRESULT(0));
	}

	// Navigation keys update selection; let EDIT perform the native move and
	// resolve directed anchor/active afterwards.
	if matches!(
		key,
		k if k == VK_LEFT.0
			|| k == VK_RIGHT.0
			|| k == VK_UP.0
			|| k == VK_DOWN.0
			|| k == VK_HOME.0
			|| k == VK_END.0
			|| k == VK_PRIOR.0
			|| k == VK_NEXT.0
	) {
		let hint = if shift {
			if matches!(
				key,
				k if k == VK_LEFT.0 || k == VK_UP.0 || k == VK_HOME.0 || k == VK_PRIOR.0
			) {
				SelectionHint::Backward
			} else {
				SelectionHint::Forward
			}
		} else {
			SelectionHint::Unknown
		};
		// SAFETY: Forward navigation key to EDIT control.
		let result = unsafe { DefSubclassProc(hwnd, WM_KEYDOWN, wparam, lparam) };
		state.sync_selection_after_input(hint);
		return Some(result);
	}

	None
}

fn handle_char(state: &Rc<TextViewState>, wparam: WPARAM) -> Option<LRESULT> {
	let unit = wparam.0 as u16;

	// Swallow Ctrl+A character echo.
	if unit == 0x01 {
		return Some(LRESULT(0));
	}

	// Allow Ctrl+C (0x03) to pass through natively for copy.
	if unit == 0x03 {
		return None;
	}

	// Ctrl+X / Ctrl+V character echoes are handled in WM_KEYDOWN.
	if unit == 0x16 || unit == 0x18 {
		return Some(LRESULT(0));
	}

	match unit {
		0x0D => {
			state.surrogate.borrow_mut().clear();
			state.queue_intent(TextEditKind::InsertLineBreak);
		}
		0x08 => {
			state.surrogate.borrow_mut().clear();
			state.queue_intent(TextEditKind::DeleteBackward);
		}
		0x09 => {
			state.surrogate.borrow_mut().clear();
			if state.config.capture_tab {
				state.queue_intent(TextEditKind::InsertText(Arc::from([0x09_u16])));
			}
		}
		0x7F => {}
		u if u < 0x20 => {}
		u => {
			let decoded = state.surrogate.borrow_mut().push(u);

			if let Some(decoded) = decoded {
				state.queue_intent(TextEditKind::InsertText(Arc::from(decoded.as_slice())));
			}
		}
	}

	Some(LRESULT(0))
}

fn key_down(key: windows::Win32::UI::Input::KeyboardAndMouse::VIRTUAL_KEY) -> bool {
	// SAFETY: Pure keyboard state query.
	unsafe { GetKeyState(i32::from(key.0)) < 0 }
}

fn read_em_getsel(hwnd: HWND) -> (u32, u32) {
	let mut start = 0_u32;
	let mut end = 0_u32;
	// SAFETY: Passing pointers retrieves full 32-bit UTF-16 offsets even past
	// 65,535.
	unsafe {
		SendMessageW(
			hwnd,
			EM_GETSEL,
			Some(WPARAM((&raw mut start) as usize)),
			Some(LPARAM((&raw mut end) as isize)),
		);
	}
	(start.min(end), start.max(end))
}

fn caret_side_hint(hwnd: HWND, range: (u32, u32)) -> SelectionHint {
	// SAFETY: Only inspect caret position when this control has focus.
	unsafe {
		if GetFocus() != hwnd {
			return SelectionHint::Unknown;
		}

		let mut caret = POINT::default();

		if GetCaretPos(&raw mut caret).is_err() {
			return SelectionHint::Unknown;
		}

		let start_pos = SendMessageW(hwnd, EM_POSFROMCHAR, Some(WPARAM(range.0 as usize)), None).0;
		let end_pos = SendMessageW(hwnd, EM_POSFROMCHAR, Some(WPARAM(range.1 as usize)), None).0;

		if start_pos == -1 || end_pos == -1 {
			return SelectionHint::Unknown;
		}

		let sx = i32::from((start_pos & 0xffff) as u16 as i16);
		let sy = i32::from(((start_pos >> 16) & 0xffff) as u16 as i16);
		let ex = i32::from((end_pos & 0xffff) as u16 as i16);
		let ey = i32::from(((end_pos >> 16) & 0xffff) as u16 as i16);

		let dist_start = (caret.x - sx).abs() + (caret.y - sy).abs();
		let dist_end = (caret.x - ex).abs() + (caret.y - ey).abs();

		match dist_start.cmp(&dist_end) {
			std::cmp::Ordering::Less => SelectionHint::Backward,
			std::cmp::Ordering::Greater => SelectionHint::Forward,
			std::cmp::Ordering::Equal => SelectionHint::Unknown,
		}
	}
}

/// Inspects `CF_UNICODETEXT` on the clipboard without copying the payload,
/// capping the NUL scan at `max_units + 1`.
fn inspect_clipboard(hwnd: HWND, max_units: usize) -> Option<BulkText> {
	// SAFETY: Clipboard is opened, read strictly within `GlobalSize`, unlocked,
	// and closed before returning.
	unsafe {
		if OpenClipboard(Some(hwnd)).is_err() {
			return None;
		}

		let sequence = GetClipboardSequenceNumber();
		let Ok(handle): windows::core::Result<HANDLE> = GetClipboardData(CF_UNICODETEXT) else {
			let _ = CloseClipboard();
			return None;
		};
		let hglobal = HGLOBAL(handle.0);
		let ptr = GlobalLock(hglobal);

		if ptr.is_null() {
			let _ = CloseClipboard();
			return None;
		}

		let byte_size = GlobalSize(hglobal);
		let available = byte_size / 2;
		let scan_cap = max_units.saturating_add(1);
		let scan_len = available.min(scan_cap);
		let slice = std::slice::from_raw_parts(ptr.cast::<u16>(), scan_len);
		let count = model::count_utf16_bounded(slice, available, max_units);

		let _ = GlobalUnlock(hglobal);
		let _ = CloseClipboard();

		Some(BulkText {
			source: BulkTextSource::Clipboard,
			count,
			origin: BulkOrigin::Clipboard { hwnd, sequence },
			cached: Rc::new(OnceCell::new()),
		})
	}
}

fn read_clipboard_utf16(
	hwnd: HWND,
	expected_sequence: u32,
	max_units: usize,
) -> Result<Arc<[u16]>, BulkTextError> {
	// SAFETY: Clipboard is opened, sequence checked, bounded slice copied into
	// an `Arc<[u16]>`, unlocked, and closed on every path.
	unsafe {
		if OpenClipboard(Some(hwnd)).is_err() {
			return Err(BulkTextError::Unavailable);
		}

		if GetClipboardSequenceNumber() != expected_sequence {
			let _ = CloseClipboard();
			return Err(BulkTextError::SourceChanged);
		}

		let Ok(handle): windows::core::Result<HANDLE> = GetClipboardData(CF_UNICODETEXT) else {
			let _ = CloseClipboard();
			return Err(BulkTextError::Unavailable);
		};
		let hglobal = HGLOBAL(handle.0);
		let ptr = GlobalLock(hglobal);

		if ptr.is_null() {
			let _ = CloseClipboard();
			return Err(BulkTextError::Unavailable);
		}

		let available = GlobalSize(hglobal) / 2;
		let scan_len = available.min(max_units.saturating_add(1));
		let slice = std::slice::from_raw_parts(ptr.cast::<u16>(), scan_len);

		let len = if let Some(pos) = slice.iter().position(|&u| u == 0) {
			pos
		} else {
			available
		};

		if len > max_units {
			let count = if scan_len >= len {
				Utf16Count::Exact(len)
			} else {
				Utf16Count::AtLeast(max_units.saturating_add(1))
			};
			let _ = GlobalUnlock(hglobal);
			let _ = CloseClipboard();
			return Err(BulkTextError::LimitExceeded {
				count,
				limit: max_units,
			});
		}

		let copied: Arc<[u16]> = Arc::from(&slice[..len]);
		let _ = GlobalUnlock(hglobal);
		let _ = CloseClipboard();
		Ok(copied)
	}
}

fn read_ime_result(hwnd: HWND, max_units: usize) -> Option<BulkText> {
	// SAFETY: Queries IME result length first; skips allocation and copy when
	// the payload exceeds `max_units`.
	unsafe {
		let himc = ImmGetContext(hwnd);

		if himc.0.is_null() {
			return None;
		}

		let byte_len = ImmGetCompositionStringW(himc, GCS_RESULTSTR, None, 0);

		if byte_len <= 0 {
			let _ = ImmReleaseContext(hwnd, himc);
			return None;
		}

		let units = (byte_len as usize) / 2;

		if units > max_units {
			let _ = ImmReleaseContext(hwnd, himc);
			return Some(BulkText::from_ime_overflow(units, max_units));
		}

		let mut buffer = vec![0_u16; units];
		let written = ImmGetCompositionStringW(
			himc,
			GCS_RESULTSTR,
			Some(buffer.as_mut_ptr().cast()),
			(units * 2) as u32,
		);
		let _ = ImmReleaseContext(hwnd, himc);

		if written < 0 {
			return None;
		}

		buffer.truncate(((written as usize) / 2).min(units));
		Some(BulkText::from_ime_units(Arc::from(buffer)))
	}
}
