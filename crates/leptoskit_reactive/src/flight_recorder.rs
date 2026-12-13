//! Bounded zero-PII production causal flight recorder and static site registry.
//!
//! Every reactive write, effect execution, disposal, route change, or app-level
//! milestone can be recorded into a fixed-size 64-entry ring buffer (~2 KiB)
//! carrying only static source locations / compact [`SiteId`]s, transaction
//! ids, and static category tags — never user text, request bodies, or PII.
//!
//! On panic, caught error boundary, hydration mismatch, or latency SLA breach,
//! [`snapshot`] and [`format_for_panic`] hand agents and `leptoskit_apm` the
//! exact causal trail leading up to the failure.

#[cfg(any(test, feature = "diagnostics"))]
use std::cell::RefCell;
use std::collections::BTreeMap;
#[cfg(any(test, feature = "diagnostics"))]
use std::fmt::Write as _;
use std::panic::Location;
#[cfg(any(test, feature = "diagnostics"))]
use std::sync::atomic::AtomicBool;
#[cfg(any(test, feature = "diagnostics"))]
use std::sync::atomic::Ordering;

use crate::id::NodeId;
use crate::id::SiteId;
use crate::id::SourceSite;
use crate::id::TxId;
use crate::sync::RwLock;

/// Fixed ring-buffer capacity: bounded memory even under sustained load.
pub const CAPACITY: usize = 64;

#[cfg(any(test, feature = "diagnostics"))]
static ENABLED: AtomicBool = AtomicBool::new(true);

/// Category of causal breadcrumb stored in the flight recorder.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
pub enum FlightEventKind {
	/// A signal or trigger was written.
	SignalSet,
	/// A memo recomputed.
	MemoRun,
	/// An effect executed.
	EffectRun,
	/// A reactive owner or node was disposed.
	Disposed,
	/// A disposed handle was accessed.
	UseAfterDispose,
	/// A reactive cycle or infinite effect loop was detected.
	CycleDetected,
	/// Application-level route transition (static route template only).
	RouteChange,
	/// Application-level RPC / query lifecycle milestone (static operation name
	/// only).
	Operation,
	/// User interaction milestone (static action tag only).
	Action,
	/// Panic or fatal boundary capture.
	Panic,
}

impl FlightEventKind {
	/// Short display label.
	#[must_use]
	pub const fn as_str(self) -> &'static str {
		match self {
			Self::SignalSet => "signal_set",
			Self::MemoRun => "memo_run",
			Self::EffectRun => "effect_run",
			Self::Disposed => "disposed",
			Self::UseAfterDispose => "use_after_dispose",
			Self::CycleDetected => "cycle_detected",
			Self::RouteChange => "route_change",
			Self::Operation => "operation",
			Self::Action => "action",
			Self::Panic => "panic",
		}
	}
}

/// One compact causal breadcrumb inside the ring buffer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RawFlightEvent {
	/// Monotonic per-thread sequence number.
	pub seq: u64,
	/// Transaction active at recording time.
	pub tx: TxId,
	/// Event category.
	pub kind: FlightEventKind,
	/// Optional reactive node id.
	pub node: Option<NodeId>,
	/// Static source location (never allocated at runtime).
	pub location: Option<&'static Location<'static>>,
	/// Static, low-cardinality tag (route template, RPC op name, component
	/// name).
	pub tag: Option<&'static str>,
}

/// Owned, serializable representation of a [`RawFlightEvent`].
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct FlightEvent {
	/// Monotonic sequence number.
	pub seq: u64,
	/// Transaction active at recording time.
	pub tx: TxId,
	/// Event category.
	pub kind: FlightEventKind,
	/// Optional reactive node id.
	#[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
	pub node: Option<NodeId>,
	/// Compact site id registered in the global site table.
	#[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
	pub site_id: Option<SiteId>,
	/// Symbolicated source location when available.
	#[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
	pub location: Option<SourceSite>,
	/// Static, low-cardinality tag.
	#[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
	pub tag: Option<String>,
}

impl From<RawFlightEvent> for FlightEvent {
	fn from(raw: RawFlightEvent) -> Self {
		let site_id = raw.location.map(|loc| register_site(loc, raw.tag));
		Self {
			seq: raw.seq,
			tx: raw.tx,
			kind: raw.kind,
			node: raw.node,
			site_id,
			location: raw.location.map(SourceSite::from_location),
			tag: raw.tag.map(str::to_owned),
		}
	}
}

#[cfg(any(test, feature = "diagnostics"))]
struct RingBuffer {
	slots: [Option<RawFlightEvent>; CAPACITY],
	cursor: usize,
	total_recorded: u64,
}

#[cfg(any(test, feature = "diagnostics"))]
impl RingBuffer {
	const fn new() -> Self {
		Self {
			slots: [None; CAPACITY],
			cursor: 0,
			total_recorded: 0,
		}
	}

	fn push(
		&mut self,
		kind: FlightEventKind,
		tx: TxId,
		node: Option<NodeId>,
		location: Option<&'static Location<'static>>,
		tag: Option<&'static str>,
	) {
		self.total_recorded = self.total_recorded.saturating_add(1);
		let event = RawFlightEvent {
			seq: self.total_recorded,
			tx,
			kind,
			node,
			location,
			tag,
		};
		self.slots[self.cursor] = Some(event);
		self.cursor = (self.cursor + 1) % CAPACITY;
	}

	/// The retained events, oldest first.
	fn events(&self) -> impl DoubleEndedIterator<Item = &RawFlightEvent> {
		let (newest, oldest) = self.slots.split_at(self.cursor);
		oldest.iter().chain(newest).flatten()
	}

	fn snapshot(&self) -> Vec<FlightEvent> {
		self.events().copied().map(FlightEvent::from).collect()
	}

	fn clear(&mut self) {
		self.slots = [None; CAPACITY];
		self.cursor = 0;
	}
}

#[cfg(any(test, feature = "diagnostics"))]
thread_local! {
	#[cfg_attr(target_os = "android", expect(clippy::missing_const_for_thread_local, reason = "Android fallback TLS: rust-clippy#13422"))]
	static RECORDER: RefCell<RingBuffer> = const { RefCell::new(RingBuffer::new()) };
}

/// Enables or disables flight recorder capture globally.
#[cfg(any(test, feature = "diagnostics"))]
pub fn set_enabled(enabled: bool) {
	ENABLED.store(enabled, Ordering::Relaxed);
}

/// Enables or disables flight recorder capture globally (no-op without the
/// `diagnostics` feature).
#[cfg(not(any(test, feature = "diagnostics")))]
#[inline]
pub fn set_enabled(_enabled: bool) {}

/// Whether flight recorder capture is enabled.
#[cfg(any(test, feature = "diagnostics"))]
#[inline]
#[must_use]
pub fn is_enabled() -> bool {
	ENABLED.load(Ordering::Relaxed)
}

/// Whether flight recorder capture is enabled (always `false` without the
/// `diagnostics` feature).
#[cfg(not(any(test, feature = "diagnostics")))]
#[inline]
#[must_use]
pub fn is_enabled() -> bool {
	false
}

/// Records one static causal breadcrumb into the current thread's ring buffer.
///
/// Lock-free and allocation-free on the hot path: `SiteId` deduplication is
/// deferred until [`snapshot`] is called.
#[cfg(any(test, feature = "diagnostics"))]
#[inline]
pub fn record(
	kind: FlightEventKind,
	tx: TxId,
	node: Option<NodeId>,
	location: Option<&'static Location<'static>>,
	tag: Option<&'static str>,
) {
	if !ENABLED.load(Ordering::Relaxed) {
		return;
	}

	let _ = RECORDER.try_with(|cell| {
		if let Ok(mut ring) = cell.try_borrow_mut() {
			ring.push(kind, tx, node, location, tag);
		}
	});
}

/// Records one static causal breadcrumb (zero-cost no-op without the
/// `diagnostics` feature).
#[cfg(not(any(test, feature = "diagnostics")))]
#[inline]
pub fn record(
	_kind: FlightEventKind,
	_tx: TxId,
	_node: Option<NodeId>,
	_location: Option<&'static Location<'static>>,
	_tag: Option<&'static str>,
) {
}

/// Records an application-level static breadcrumb (route template, RPC op,
/// action).
#[cfg(any(test, feature = "diagnostics"))]
#[track_caller]
pub fn breadcrumb(kind: FlightEventKind, tag: &'static str) {
	record(
		kind,
		crate::graph::current_tx(),
		None,
		Some(Location::caller()),
		Some(tag),
	);
}

/// Records an application-level static breadcrumb (zero-cost no-op without the
/// `diagnostics` feature).
#[cfg(not(any(test, feature = "diagnostics")))]
#[inline]
pub fn breadcrumb(_kind: FlightEventKind, _tag: &'static str) {}

/// Returns the current thread's retained causal trail in chronological order
/// (oldest to newest), registering deduplicated [`SiteId`] entries on demand.
#[cfg(any(test, feature = "diagnostics"))]
#[must_use]
pub fn snapshot() -> Vec<FlightEvent> {
	RECORDER
		.try_with(|cell| cell.borrow().snapshot())
		.unwrap_or_default()
}

/// Returns the current thread's retained causal trail (always empty without the
/// `diagnostics` feature).
#[cfg(not(any(test, feature = "diagnostics")))]
#[inline]
#[must_use]
pub fn snapshot() -> Vec<FlightEvent> {
	Vec::new()
}

/// Clears all retained breadcrumbs on the current thread.
#[cfg(any(test, feature = "diagnostics"))]
pub fn clear() {
	let _ = RECORDER.try_with(|cell| {
		if let Ok(mut ring) = cell.try_borrow_mut() {
			ring.clear();
		}
	});
}

/// Clears all retained breadcrumbs on the current thread (no-op without the
/// `diagnostics` feature).
#[cfg(not(any(test, feature = "diagnostics")))]
#[inline]
pub fn clear() {}

/// Formats the recent causal trail for panic hooks and agent error diagnostics.
///
/// Reads the ring buffer directly: a panic message needs no [`SiteId`], so
/// formatting one registers no sites.
#[cfg(any(test, feature = "diagnostics"))]
#[must_use]
pub fn format_for_panic(limit: usize) -> String {
	RECORDER
		.try_with(|cell| {
			cell.try_borrow()
				.map(|ring| format_events(&ring, limit))
				.unwrap_or_default()
		})
		.unwrap_or_default()
}

/// Formats the recent causal trail for panic hooks (always empty without the
/// `diagnostics` feature).
#[cfg(not(any(test, feature = "diagnostics")))]
#[inline]
#[must_use]
pub fn format_for_panic(_limit: usize) -> String {
	String::new()
}

#[cfg(any(test, feature = "diagnostics"))]
fn format_events(ring: &RingBuffer, limit: usize) -> String {
	let count = ring.events().count();

	if count == 0 {
		return String::new();
	}

	let mut out = String::from("recent causal trail:\n");

	for event in ring.events().skip(count.saturating_sub(limit)) {
		let _ = write!(
			out,
			"  [{}] {} {}",
			event.seq,
			event.tx,
			event.kind.as_str()
		);

		if let Some(node) = event.node {
			let _ = write!(out, " {node}");
		}

		if let Some(tag) = event.tag {
			let _ = write!(out, " ({tag})");
		}

		if let Some(location) = event.location {
			let _ = write!(out, " @ {location}");
		}

		out.push('\n');
	}

	out
}

/// Symbol table entry mapping a compact [`SiteId`] back to an exact source
/// location.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct SiteEntry {
	/// Compact numeric site identifier.
	pub id: SiteId,
	/// Source file path.
	pub file: String,
	/// One-based line number.
	pub line: u32,
	/// One-based column number.
	pub column: u32,
	/// Optional static label (component, route, or operation name).
	#[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
	pub label: Option<String>,
}

type SiteKey = (&'static str, u32, u32, Option<&'static str>);

struct SiteTable {
	by_key: BTreeMap<SiteKey, SiteId>,
	entries: Vec<SiteEntry>,
}

impl SiteTable {
	const fn new() -> Self {
		Self {
			by_key: BTreeMap::new(),
			entries: Vec::new(),
		}
	}
}

static SITES: RwLock<SiteTable> = RwLock::new(SiteTable::new());

/// Registers a static `Location` (and optional static label) and returns its
/// deduplicated compact [`SiteId`].
#[must_use]
pub fn register_site(location: &'static Location<'static>, label: Option<&'static str>) -> SiteId {
	let key: SiteKey = (location.file(), location.line(), location.column(), label);

	if let Some(&id) = SITES.read().by_key.get(&key) {
		return id;
	}

	let mut table = SITES.write();

	if let Some(&id) = table.by_key.get(&key) {
		return id;
	}

	let id = SiteId(u32::try_from(table.entries.len() + 1).unwrap_or(u32::MAX));
	table.by_key.insert(key, id);

	table.entries.push(SiteEntry {
		id,
		file: location.file().to_owned(),
		line: location.line(),
		column: location.column(),
		label: label.map(str::to_owned),
	});
	id
}

/// Resolves a compact [`SiteId`] back to its [`SiteEntry`], when registered.
#[must_use]
pub fn lookup_site(id: SiteId) -> Option<SiteEntry> {
	let idx = usize::try_from(id.0.checked_sub(1)?).ok()?;
	SITES.read().entries.get(idx).cloned()
}

/// Exports the full symbol table of registered sites for APM / release
/// artifacts.
#[must_use]
pub fn export_site_map() -> Vec<SiteEntry> {
	SITES.read().entries.clone()
}
