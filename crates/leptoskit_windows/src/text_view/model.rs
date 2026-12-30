//! Pure state machine, validation, and selection logic for controlled
//! [`TextView`](super::TextView) controls.
//!
//! This module has no Win32 dependencies so its invariants are unit-tested on
//! every host platform.

use std::collections::VecDeque;
use std::fmt;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering;

/// Maximum UTF-16 code units accepted by a Win32 multiline `EDIT` control
/// (`0x7FFF_FFFE`).
pub const MAX_TEXT_VIEW_UTF16_UNITS: usize = i32::MAX as usize - 1;

static NEXT_BINDING: AtomicU64 = AtomicU64::new(1);

/// Monotonically allocated binding token distinguishing attachments and rebinds
/// even when document text and selection are identical.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct TextViewBinding(u64);

impl TextViewBinding {
	/// Allocates a process-unique binding token starting at 1.
	pub fn next() -> Self {
		Self(NEXT_BINDING.fetch_add(1, Ordering::Relaxed))
	}

	/// Returns the numeric binding token.
	pub const fn get(self) -> u64 {
		self.0
	}
}

/// A directed selection expressed in UTF-16 code unit offsets.
///
/// `anchor` is where the selection started; `active` is where the caret is.
/// Backward selections have `anchor > active`.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub struct TextSelection {
	/// Stationary end of the selection in UTF-16 code units.
	pub anchor: u32,
	/// Moving end (caret) of the selection in UTF-16 code units.
	pub active: u32,
}

impl TextSelection {
	/// Creates a directed selection from `anchor` to `active`.
	pub const fn new(anchor: u32, active: u32) -> Self {
		Self { anchor, active }
	}

	/// Creates a collapsed caret at `offset`.
	pub const fn caret(offset: u32) -> Self {
		Self {
			anchor: offset,
			active: offset,
		}
	}

	/// The lower UTF-16 offset of the selection range.
	pub const fn start(self) -> u32 {
		if self.anchor <= self.active {
			self.anchor
		} else {
			self.active
		}
	}

	/// The upper UTF-16 offset of the selection range.
	pub const fn end(self) -> u32 {
		if self.anchor >= self.active {
			self.anchor
		} else {
			self.active
		}
	}

	/// Whether the selection is a collapsed caret (`anchor == active`).
	pub const fn is_empty(self) -> bool {
		self.anchor == self.active
	}

	/// Whether the active caret precedes the anchor (`anchor > active`).
	pub const fn is_backward(self) -> bool {
		self.anchor > self.active
	}
}

/// Input Method Editor policy for a controlled `TextView`.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum TextViewImeMode {
	/// Disallow native composition mutation and emit only finalized IME commit
	/// strings as [`BulkText`](super::BulkText).
	#[default]
	CommitOnly,
	/// Detach the native IMM context while the `TextView` is attached.
	Disabled,
}

/// Configuration for attaching a controlled `TextView` to a `TextArea` control.
#[allow(
	clippy::struct_excessive_bools,
	reason = "mirrors the requested public TextViewConfig fields"
)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextViewConfig {
	/// Maximum UTF-16 code units inspected or buffered for clipboard paste or
	/// IME commit payloads.
	pub max_bulk_utf16_units: usize,
	/// How native IME composition and commits are handled.
	pub ime: TextViewImeMode,
	/// Whether cut triggers emit `Cut` edit intents.
	pub allow_cut: bool,
	/// Whether paste triggers inspect the clipboard and emit `Paste` intents.
	pub allow_paste: bool,
	/// Whether `WM_CLEAR` emits `DeleteSelection` intents.
	pub allow_clear: bool,
	/// Whether Tab is kept by the control as an edit intent instead of moving
	/// dialog focus.
	pub capture_tab: bool,
}

impl Default for TextViewConfig {
	fn default() -> Self {
		Self {
			max_bulk_utf16_units: 65_536,
			ime: TextViewImeMode::CommitOnly,
			allow_cut: true,
			allow_paste: true,
			allow_clear: true,
			capture_tab: false,
		}
	}
}

/// Exact or lower-bound UTF-16 code unit count for a deferred bulk text payload.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Utf16Count {
	/// The exact number of UTF-16 code units is known.
	Exact(usize),
	/// At least this many UTF-16 code units are present (scan stopped at a cap).
	AtLeast(usize),
}

impl Utf16Count {
	/// Returns the exact count when known.
	pub const fn exact(self) -> Option<usize> {
		match self {
			Self::Exact(n) => Some(n),
			Self::AtLeast(_) => None,
		}
	}

	/// Returns whether the count is known to exceed `limit`.
	pub const fn exceeds(self, limit: usize) -> bool {
		match self {
			Self::Exact(n) | Self::AtLeast(n) => n > limit,
		}
	}

	/// Returns the known minimum number of UTF-16 code units.
	pub const fn min_units(self) -> usize {
		match self {
			Self::Exact(n) | Self::AtLeast(n) => n,
		}
	}
}

/// Where a [`BulkText`](super::BulkText) edit payload originated.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum BulkTextSource {
	/// Native Windows clipboard (`CF_UNICODETEXT`).
	Clipboard,
	/// Finalized IME composition result string.
	ImeCommit,
}

/// Errors produced when acquiring a deferred [`BulkText`](super::BulkText) payload.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BulkTextError {
	/// The payload length exceeds the caller-supplied or configured limit.
	LimitExceeded {
		/// Observed exact or lower-bound UTF-16 length.
		count: Utf16Count,
		/// Maximum allowed UTF-16 code units.
		limit: usize,
	},
	/// The clipboard sequence number changed between the paste intent and
	/// acquisition.
	SourceChanged,
	/// The clipboard could not be opened or did not contain `CF_UNICODETEXT`.
	Unavailable,
}

impl fmt::Display for BulkTextError {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		match self {
			Self::LimitExceeded { count, limit } => match count {
				Utf16Count::Exact(n) => {
					write!(f, "bulk text of {n} UTF-16 units exceeds limit of {limit}")
				}
				Utf16Count::AtLeast(n) => write!(
					f,
					"bulk text of at least {n} UTF-16 units exceeds limit of {limit}"
				),
			},
			Self::SourceChanged => f.write_str("clipboard contents changed before acquisition"),
			Self::Unavailable => f.write_str("clipboard text is unavailable"),
		}
	}
}

impl std::error::Error for BulkTextError {}

/// Errors returned by controlled `TextView` attachment and operations.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TextViewError {
	/// The target node is not a live `TextArea` widget with an `EDIT` control.
	NotATextArea,
	/// A `TextView` is already attached to this node.
	AlreadyAttached,
	/// The `TextView` has been detached or its native control was destroyed.
	Detached,
	/// Supplied UTF-16 text contained an interior NUL (`0x0000`) code unit.
	InteriorNul,
	/// Supplied UTF-16 text exceeded [`MAX_TEXT_VIEW_UTF16_UNITS`].
	TextTooLong {
		/// Supplied UTF-16 code unit length.
		len: usize,
		/// Maximum supported UTF-16 code unit length.
		max: usize,
	},
	/// Selection anchor or active offset exceeded the document length.
	SelectionOutOfBounds {
		/// Invalid selection.
		selection: TextSelection,
		/// Document length in UTF-16 code units.
		len: usize,
	},
	/// Native control text exceeded the requested readback limit.
	ReadbackLimitExceeded {
		/// Native length reported by `GetWindowTextLengthW`.
		actual: usize,
		/// Caller-supplied limit in UTF-16 code units.
		limit: usize,
	},
}

impl fmt::Display for TextViewError {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		match self {
			Self::NotATextArea => f.write_str("node is not a live TextArea control"),
			Self::AlreadyAttached => f.write_str("node already has an attached TextView"),
			Self::Detached => f.write_str("TextView is detached or destroyed"),
			Self::InteriorNul => f.write_str("TextView text must not contain interior NUL units"),
			Self::TextTooLong { len, max } => {
				write!(f, "TextView text length {len} exceeds maximum {max}")
			}
			Self::SelectionOutOfBounds { selection, len } => write!(
				f,
				"selection ({}, {}) is out of bounds for length {len}",
				selection.anchor, selection.active
			),
			Self::ReadbackLimitExceeded { actual, limit } => {
				write!(
					f,
					"readback length {actual} UTF-16 units exceeds limit of {limit}"
				)
			}
		}
	}
}

impl std::error::Error for TextViewError {}

/// Counts UTF-16 code units up to a NUL terminator inside `slice`, capped at
/// `max_units.saturating_add(1)` so oversized payloads never overstate the
/// minimum known length.
pub fn count_utf16_bounded(slice: &[u16], available: usize, max_units: usize) -> Utf16Count {
	let scan_cap = max_units.saturating_add(1);
	let scanned = &slice[..slice.len().min(scan_cap)];

	if let Some(pos) = scanned.iter().position(|&u| u == 0) {
		Utf16Count::Exact(pos)
	} else if available <= scan_cap {
		Utf16Count::Exact(available)
	} else {
		Utf16Count::AtLeast(scan_cap)
	}
}

/// Validates UTF-16 text and a directed selection against Win32 `EDIT` limits.
pub fn validate_snapshot(utf16: &[u16], selection: TextSelection) -> Result<(), TextViewError> {
	if utf16.len() > MAX_TEXT_VIEW_UTF16_UNITS {
		return Err(TextViewError::TextTooLong {
			len: utf16.len(),
			max: MAX_TEXT_VIEW_UTF16_UNITS,
		});
	}

	if utf16.contains(&0) {
		return Err(TextViewError::InteriorNul);
	}

	let len = utf16.len();

	if (selection.anchor as usize) > len || (selection.active as usize) > len {
		return Err(TextViewError::SelectionOutOfBounds { selection, len });
	}

	Ok(())
}

/// Validates a selection against a known UTF-16 document length.
pub fn validate_selection(selection: TextSelection, len: usize) -> Result<(), TextViewError> {
	if (selection.anchor as usize) > len || (selection.active as usize) > len {
		return Err(TextViewError::SelectionOutOfBounds { selection, len });
	}

	Ok(())
}

/// Hint describing how a native selection range was produced.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum SelectionHint {
	/// No directional information is available beyond `prev` and `range`.
	Unknown,
	/// Prefer a forward selection (`anchor <= active`).
	Forward,
	/// Prefer a backward selection (`anchor >= active`).
	Backward,
	/// Anchor is known explicitly.
	#[cfg_attr(not(test), allow(dead_code))]
	Anchor(u32),
	/// The entire document was selected (`anchor = 0, active = end`).
	#[cfg_attr(not(test), allow(dead_code))]
	SelectAll,
}

/// Resolves a directed [`TextSelection`] from an unordered Win32 `EM_GETSEL`
/// range `(start, end)`.
pub fn resolve_directed_selection(
	prev: TextSelection,
	range: (u32, u32),
	hint: SelectionHint,
) -> TextSelection {
	let (s, e) = (range.0.min(range.1), range.0.max(range.1));

	if s == e {
		return TextSelection::caret(s);
	}

	match hint {
		SelectionHint::SelectAll => TextSelection::new(0, e),
		SelectionHint::Anchor(anchor) if anchor == s => TextSelection::new(s, e),
		SelectionHint::Anchor(anchor) if anchor == e => TextSelection::new(e, s),
		SelectionHint::Anchor(_) | SelectionHint::Unknown => {
			if prev.anchor == s {
				TextSelection::new(s, e)
			} else if prev.anchor == e || prev.is_backward() {
				TextSelection::new(e, s)
			} else {
				TextSelection::new(s, e)
			}
		}
		SelectionHint::Forward => TextSelection::new(s, e),
		SelectionHint::Backward => TextSelection::new(e, s),
	}
}

/// Models Win32 `EM_SETSEL(wParam, lParam)` semantics, preserving reversed
/// `(anchor > active)` selections.
pub fn selection_from_em_setsel(
	wparam: usize,
	lparam: isize,
	text_len: u32,
	current: TextSelection,
) -> TextSelection {
	if wparam == usize::MAX {
		return TextSelection::caret(current.active.min(text_len));
	}

	let anchor = wparam.min(text_len as usize) as u32;
	let active = if lparam == -1 {
		text_len
	} else if lparam < 0 {
		0
	} else {
		(lparam as usize).min(text_len as usize) as u32
	};

	TextSelection::new(anchor, active)
}

/// Decoded UTF-16 output from [`SurrogateBuffer`].
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum DecodedUtf16 {
	/// A single BMP UTF-16 code unit.
	One(u16),
	/// A valid high+low surrogate pair.
	Pair([u16; 2]),
}

impl DecodedUtf16 {
	/// Returns the decoded UTF-16 code units as a slice.
	pub fn as_slice(&self) -> &[u16] {
		match self {
			Self::One(unit) => std::slice::from_ref(unit),
			Self::Pair(pair) => pair.as_slice(),
		}
	}
}

/// Combines UTF-16 surrogate pairs delivered one `WM_CHAR` unit at a time and
/// drops unpaired surrogates cleanly without corrupting subsequent characters.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SurrogateBuffer {
	pending_high: Option<u16>,
}

impl SurrogateBuffer {
	/// Creates an empty decoder.
	pub const fn new() -> Self {
		Self { pending_high: None }
	}

	/// Feeds one UTF-16 code unit.
	pub fn push(&mut self, unit: u16) -> Option<DecodedUtf16> {
		match unit {
			0xD800..=0xDBFF => {
				self.pending_high = Some(unit);
				None
			}
			0xDC00..=0xDFFF => self
				.pending_high
				.take()
				.map(|high| DecodedUtf16::Pair([high, unit])),
			_ => {
				self.pending_high = None;
				Some(DecodedUtf16::One(unit))
			}
		}
	}

	/// Clears any pending unpaired high surrogate.
	pub fn clear(&mut self) {
		self.pending_high = None;
	}
}

/// Snapshot of every epoch that invalidates queued edit intents when changed.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct EditEpoch {
	/// Unique attachment/rebind token.
	pub binding: TextViewBinding,
	/// Monotonic document revision incremented on publish/rebind.
	pub revision: u64,
	/// Monotonic selection epoch incremented when the directed selection changes.
	pub selection_epoch: u64,
	/// Monotonic focus epoch incremented on focus gain/loss.
	pub focus_epoch: u64,
}

#[derive(Clone, Debug)]
struct QueuedEdit<T> {
	epoch: EditEpoch,
	selection: TextSelection,
	payload: T,
}

/// FIFO queue of edit intents gated by [`EditEpoch`] and [`TextSelection`].
#[derive(Clone, Debug)]
pub struct PendingQueue<T> {
	items: VecDeque<QueuedEdit<T>>,
}

impl<T> Default for PendingQueue<T> {
	fn default() -> Self {
		Self {
			items: VecDeque::new(),
		}
	}
}

impl<T> PendingQueue<T> {
	/// Creates an empty queue.
	pub fn new() -> Self {
		Self::default()
	}

	/// Enqueues an intent bound to `epoch` and `selection`.
	pub fn push(&mut self, epoch: EditEpoch, selection: TextSelection, payload: T) {
		self.items.push_back(QueuedEdit {
			epoch,
			selection,
			payload,
		});
	}

	/// Pops the next queued item, returning `Some` only if both its epoch and
	/// selection match the current state. Stale entries are discarded.
	pub fn pop_valid(
		&mut self,
		current_epoch: EditEpoch,
		current_selection: TextSelection,
	) -> Option<(EditEpoch, TextSelection, T)> {
		while let Some(item) = self.items.pop_front() {
			if item.epoch == current_epoch && item.selection == current_selection {
				return Some((item.epoch, item.selection, item.payload));
			}
		}

		None
	}

	/// Discards every pending edit intent.
	pub fn revoke_all(&mut self) {
		self.items.clear();
	}

	/// Whether there are no pending edits.
	pub fn is_empty(&self) -> bool {
		self.items.is_empty()
	}

	/// Number of queued (not yet popped) edits.
	#[cfg_attr(not(test), allow(dead_code))]
	pub fn len(&self) -> usize {
		self.items.len()
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn bindings_are_monotonic_and_unique() {
		let a = TextViewBinding::next();
		let b = TextViewBinding::next();
		assert!(a.get() >= 1);
		assert!(b.get() > a.get());
		assert_ne!(a, b);
	}

	#[test]
	fn selection_helpers_preserve_direction() {
		let forward = TextSelection::new(2, 5);
		assert_eq!(forward.start(), 2);
		assert_eq!(forward.end(), 5);
		assert!(!forward.is_empty());
		assert!(!forward.is_backward());

		let backward = TextSelection::new(5, 2);
		assert_eq!(backward.start(), 2);
		assert_eq!(backward.end(), 5);
		assert!(!backward.is_empty());
		assert!(backward.is_backward());

		let caret = TextSelection::caret(4);
		assert_eq!(caret.start(), 4);
		assert_eq!(caret.end(), 4);
		assert!(caret.is_empty());
		assert!(!caret.is_backward());
	}

	#[test]
	fn utf16_count_checks_limits() {
		assert_eq!(Utf16Count::Exact(4096).exact(), Some(4096));
		assert!(!Utf16Count::Exact(4096).exceeds(4096));
		assert!(Utf16Count::Exact(4097).exceeds(4096));
		assert_eq!(Utf16Count::Exact(4097).min_units(), 4097);

		assert_eq!(Utf16Count::AtLeast(4097).exact(), None);
		assert!(Utf16Count::AtLeast(4097).exceeds(4096));
		assert!(!Utf16Count::AtLeast(4096).exceeds(4096));
		assert_eq!(Utf16Count::AtLeast(4097).min_units(), 4097);
	}

	#[test]
	fn count_utf16_bounded_reports_exact_and_lower_bound_without_overstating() {
		let mut exact_4096 = vec![u16::from(b'a'); 4096];
		exact_4096.push(0);
		assert_eq!(
			count_utf16_bounded(&exact_4096, exact_4096.len(), 4096),
			Utf16Count::Exact(4096)
		);

		let mut over_4097 = vec![u16::from(b'b'); 4097];
		over_4097.push(0);
		let capped = count_utf16_bounded(&over_4097[..4097], over_4097.len(), 4096);
		assert_eq!(capped, Utf16Count::AtLeast(4097));
		assert!(capped.exceeds(4096));
		assert_eq!(capped.min_units(), 4097);

		assert_eq!(
			count_utf16_bounded(&over_4097, over_4097.len(), 65_536),
			Utf16Count::Exact(4097)
		);
	}

	#[test]
	fn validate_snapshot_rejects_nul_and_out_of_bounds() {
		let ok = "a\r\nbc".encode_utf16().collect::<Vec<_>>();
		assert_eq!(validate_snapshot(&ok, TextSelection::new(4, 5)), Ok(()));
		assert_eq!(validate_snapshot(&ok, TextSelection::new(5, 4)), Ok(()));

		assert_eq!(
			validate_snapshot(
				&[u16::from(b'a'), 0, u16::from(b'b')],
				TextSelection::caret(0)
			),
			Err(TextViewError::InteriorNul)
		);
		assert_eq!(
			validate_snapshot(&ok, TextSelection::new(4, 6)),
			Err(TextViewError::SelectionOutOfBounds {
				selection: TextSelection::new(4, 6),
				len: 5,
			})
		);
	}

	#[test]
	fn directed_selection_resolution_handles_hints_and_crossover() {
		let prev = TextSelection::new(4, 5);
		assert_eq!(
			resolve_directed_selection(prev, (3, 3), SelectionHint::Unknown),
			TextSelection::caret(3)
		);
		assert_eq!(
			resolve_directed_selection(prev, (0, 10), SelectionHint::SelectAll),
			TextSelection::new(0, 10)
		);
		assert_eq!(
			resolve_directed_selection(prev, (2, 7), SelectionHint::Anchor(7)),
			TextSelection::new(7, 2)
		);
		assert_eq!(
			resolve_directed_selection(prev, (2, 7), SelectionHint::Anchor(2)),
			TextSelection::new(2, 7)
		);
		assert_eq!(
			resolve_directed_selection(prev, (2, 4), SelectionHint::Unknown),
			TextSelection::new(4, 2)
		);
		assert_eq!(
			resolve_directed_selection(prev, (4, 8), SelectionHint::Unknown),
			TextSelection::new(4, 8)
		);
		assert_eq!(
			resolve_directed_selection(prev, (1, 3), SelectionHint::Backward),
			TextSelection::new(3, 1)
		);
		assert_eq!(
			resolve_directed_selection(prev, (1, 3), SelectionHint::Forward),
			TextSelection::new(1, 3)
		);
	}

	#[test]
	fn em_setsel_preserves_direction_and_special_values() {
		let current = TextSelection::new(5, 3);
		assert_eq!(
			selection_from_em_setsel(usize::MAX, 0, 10, current),
			TextSelection::caret(3)
		);
		assert_eq!(
			selection_from_em_setsel(2, -1, 10, current),
			TextSelection::new(2, 10)
		);
		assert_eq!(
			selection_from_em_setsel(66_004, 66_000, 70_000, current),
			TextSelection::new(66_004, 66_000)
		);
		assert_eq!(
			selection_from_em_setsel(8, 2, 10, current),
			TextSelection::new(8, 2)
		);
	}

	#[test]
	fn surrogate_buffer_combines_pairs_and_drops_unpaired() {
		let mut buf = SurrogateBuffer::new();
		assert_eq!(buf.push(0xD83D), None);
		assert_eq!(buf.push(0xDE00), Some(DecodedUtf16::Pair([0xD83D, 0xDE00])));

		// Unpaired low surrogate is dropped cleanly.
		assert_eq!(buf.push(0xDE00), None);
		assert_eq!(
			buf.push(u16::from(b'A')),
			Some(DecodedUtf16::One(u16::from(b'A')))
		);

		// Unpaired high surrogate followed by BMP drops the high surrogate.
		assert_eq!(buf.push(0xD83D), None);
		assert_eq!(
			buf.push(u16::from(b'B')),
			Some(DecodedUtf16::One(u16::from(b'B')))
		);

		// Clear discards pending high surrogate.
		assert_eq!(buf.push(0xD83D), None);
		buf.clear();
		assert_eq!(buf.push(0xDE00), None);
	}

	#[test]
	fn pending_queue_revokes_on_any_epoch_or_selection_change() {
		let b1 = TextViewBinding::next();
		let b2 = TextViewBinding::next();
		let base = EditEpoch {
			binding: b1,
			revision: 1,
			selection_epoch: 1,
			focus_epoch: 1,
		};
		let sel = TextSelection::new(4, 5);
		let mut q = PendingQueue::new();

		q.push(base, sel, "stale-binding");
		assert!(
			q.pop_valid(
				EditEpoch {
					binding: b2,
					..base
				},
				sel
			)
			.is_none()
		);

		q.push(base, sel, "stale-revision");
		assert!(
			q.pop_valid(
				EditEpoch {
					revision: 2,
					..base
				},
				sel
			)
			.is_none()
		);

		q.push(base, sel, "stale-selection-epoch");
		assert!(
			q.pop_valid(
				EditEpoch {
					selection_epoch: 2,
					..base
				},
				sel
			)
			.is_none()
		);

		q.push(base, sel, "stale-focus");
		assert!(
			q.pop_valid(
				EditEpoch {
					focus_epoch: 2,
					..base
				},
				sel
			)
			.is_none()
		);

		q.push(base, sel, "stale-selection-value");
		assert!(q.pop_valid(base, TextSelection::new(5, 4)).is_none());

		q.push(base, sel, "valid");
		assert_eq!(q.pop_valid(base, sel), Some((base, sel, "valid")));
		assert!(q.is_empty());
	}

	#[test]
	fn default_config_and_errors_display() {
		let cfg = TextViewConfig::default();
		assert_eq!(cfg.max_bulk_utf16_units, 65_536);
		assert_eq!(cfg.ime, TextViewImeMode::CommitOnly);
		assert!(cfg.allow_cut);
		assert!(cfg.allow_paste);
		assert!(cfg.allow_clear);
		assert!(!cfg.capture_tab);

		assert!(
			BulkTextError::LimitExceeded {
				count: Utf16Count::Exact(4097),
				limit: 4096,
			}
			.to_string()
			.contains("4097")
		);
		assert!(TextViewError::InteriorNul.to_string().contains("NUL"));
	}
}
