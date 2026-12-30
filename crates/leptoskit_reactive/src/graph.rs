//! Low-level push-pull dependency graph, observer tracking, batching, and cycle
//! detection.

use std::cell::Cell;
use std::cell::RefCell;
use std::collections::VecDeque;
use std::fmt::Write as _;
use std::panic::Location;
use std::sync::Arc;
use std::sync::Weak;

use crate::edges::EdgeList;
use crate::flight_recorder;
use crate::flight_recorder::FlightEventKind;
use crate::id::NodeId;
use crate::id::NodeKind;
use crate::id::SourceSite;
use crate::id::TxId;
use crate::observer;
use crate::observer::CycleStep;

/// Maximum memo recursion depth before reporting a reactive cycle.
const MAX_EVAL_DEPTH: usize = 64;

/// Maximum effect flush passes per transaction before reporting an infinite
/// loop.
const MAX_FLUSH_PASSES: usize = 100;

/// A node participating in the reactive push-pull graph.
pub trait ReactiveNode: Send + Sync {
	/// Stable node identity for graph observation and forensics.
	fn node_id(&self) -> NodeId {
		NodeId(0)
	}

	/// Node kind for diagnostics.
	fn node_kind(&self) -> NodeKind {
		NodeKind::CustomSubscriber
	}

	/// Source location where this node was created, if captured.
	fn node_defined_at(&self) -> Option<&'static Location<'static>> {
		None
	}

	/// Marks this node as definitely needing re-evaluation.
	fn mark_dirty(&self);

	/// Marks this node as possibly stale (an indirect upstream changed).
	fn mark_check(&self);

	/// Propagates `mark_check` to downstream subscribers.
	fn mark_subscribers_check(&self);

	/// Re-evaluates if dirty/check; returns `true` if the node's output
	/// changed.
	fn update_if_necessary(&self) -> bool;
}

/// An upstream reactive source that subscribers can depend on.
pub trait Source: ReactiveNode {
	/// Registers `subscriber` as depending on this source.
	fn add_subscriber(&self, subscriber: AnySubscriber);

	/// Unregisters `subscriber` from this source.
	fn remove_subscriber(&self, subscriber: &AnySubscriber);

	/// Removes all subscribers from this source.
	fn clear_subscribers(&self);
}

/// A downstream reactive subscriber (memo, effect, or renderer binding).
pub trait Subscriber: ReactiveNode {
	/// Records `source` as an upstream dependency of this subscriber.
	fn add_source(&self, source: AnySource);

	/// Records `source` and reports whether `source` still needs
	/// `Source::add_subscriber` called for this subscriber.
	///
	/// Steady-state memos that already hold an active subscription to `source`
	/// from their previous run override this to return `false`, avoiding a
	/// redundant lock acquisition on the upstream source.
	#[doc(hidden)]
	fn track_source_edge(&self, source: AnySource) -> bool {
		self.add_source(source);
		true
	}

	/// Marks this subscriber dirty after an upstream memo finished recomputing
	/// with a changed value.
	///
	/// Effects that are currently executing and still `Clean` (meaning they are
	/// pulling that memo right now and have not observed a new write since
	/// starting) override this to avoid scheduling a redundant second run.
	#[doc(hidden)]
	fn mark_dirty_from_memo(&self) {
		self.mark_dirty();
	}

	/// Removes this subscriber from all recorded upstream sources.
	fn clear_sources(&self, subscriber: &AnySubscriber);
}

/// Type-erased weak handle to a [`Source`], identified by pointer address.
#[derive(Clone)]
pub struct AnySource(pub usize, pub Weak<dyn Source + Send + Sync>);

impl AnySource {
	/// Returns the source's [`NodeId`] if still alive.
	#[must_use]
	pub fn node_id(&self) -> Option<NodeId> {
		self.1.upgrade().map(|src| src.node_id())
	}

	/// Re-evaluates the source if necessary.
	#[must_use]
	pub fn update_if_necessary(&self) -> bool {
		self.1
			.upgrade()
			.is_some_and(|src| src.update_if_necessary())
	}

	/// Removes `subscriber` from this source if still alive.
	pub fn remove_subscriber(&self, subscriber: &AnySubscriber) {
		if let Some(src) = self.1.upgrade() {
			src.remove_subscriber(subscriber);
		}
	}
}

impl PartialEq for AnySource {
	fn eq(&self, other: &Self) -> bool {
		self.0 == other.0
	}
}

impl Eq for AnySource {}

/// Type-erased weak handle to a [`Subscriber`], identified by pointer address.
#[derive(Clone)]
pub struct AnySubscriber(pub usize, pub Weak<dyn Subscriber + Send + Sync>);

impl AnySubscriber {
	/// Returns the subscriber's [`NodeId`] if still alive.
	#[must_use]
	pub fn node_id(&self) -> Option<NodeId> {
		self.1.upgrade().map(|sub| sub.node_id())
	}

	/// Records `source` on this subscriber if still alive.
	pub fn add_source(&self, source: AnySource) {
		if let Some(sub) = self.1.upgrade() {
			sub.add_source(source);
		}
	}

	/// Records `source` on this subscriber and returns whether the upstream
	/// source still needs `add_subscriber` called.
	pub(crate) fn track_source_edge(&self, source: AnySource) -> bool {
		self.1
			.upgrade()
			.is_some_and(|sub| sub.track_source_edge(source))
	}

	/// Marks this subscriber dirty if still alive.
	pub fn mark_dirty(&self) {
		if let Some(sub) = self.1.upgrade() {
			sub.mark_dirty();
		}
	}

	/// Marks this subscriber dirty after an upstream memo recomputed with a
	/// changed value.
	pub(crate) fn mark_dirty_from_memo(&self) {
		if let Some(sub) = self.1.upgrade() {
			sub.mark_dirty_from_memo();
		}
	}

	/// Marks this subscriber check if still alive.
	pub fn mark_check(&self) {
		if let Some(sub) = self.1.upgrade() {
			sub.mark_check();
		}
	}

	/// Runs `fun` with this subscriber installed as the active observer.
	pub fn with_observer<T>(&self, fun: impl FnOnce() -> T) -> T {
		with_active_observer(Some(self.clone()), fun)
	}
}

impl PartialEq for AnySubscriber {
	fn eq(&self, other: &Self) -> bool {
		self.0 == other.0
	}
}

impl Eq for AnySubscriber {}

/// Converts a concrete source into an [`AnySource`].
pub trait ToAnySource {
	/// Returns the type-erased weak source handle.
	fn to_any_source(&self) -> AnySource;
}

/// Converts a concrete subscriber into an [`AnySubscriber`].
pub trait ToAnySubscriber {
	/// Returns the type-erased weak subscriber handle.
	fn to_any_subscriber(&self) -> AnySubscriber;
}

/// Runs a closure while a subscriber is installed as the active reactive
/// observer.
pub trait WithObserver {
	/// Runs `fun` with `self` tracking every reactive read made inside it.
	fn with_observer<T>(&self, fun: impl FnOnce() -> T) -> T;
}

impl WithObserver for AnySubscriber {
	fn with_observer<T>(&self, fun: impl FnOnce() -> T) -> T {
		with_active_observer(Some(self.clone()), fun)
	}
}

/// A queued effect callback awaiting flush at the end of a write or [`batch`].
pub(crate) trait ScheduledEffect: Send + Sync {
	fn node_id(&self) -> NodeId;
	fn node_kind(&self) -> NodeKind;
	fn defined_at(&self) -> Option<&'static Location<'static>>;
	fn run_scheduled(&self, tx: TxId);
}

thread_local! {
	#[cfg_attr(target_os = "android", expect(clippy::missing_const_for_thread_local, reason = "Android fallback TLS: rust-clippy#13422"))]
	static ACTIVE_OBSERVER: RefCell<Option<AnySubscriber>> = const { RefCell::new(None) };
	#[cfg_attr(target_os = "android", expect(clippy::missing_const_for_thread_local, reason = "Android fallback TLS: rust-clippy#13422"))]
	static UNTRACK_DEPTH: Cell<u32> = const { Cell::new(0) };
	#[cfg_attr(target_os = "android", expect(clippy::missing_const_for_thread_local, reason = "Android fallback TLS: rust-clippy#13422"))]
	static BATCH_DEPTH: Cell<u32> = const { Cell::new(0) };
	#[cfg_attr(target_os = "android", expect(clippy::missing_const_for_thread_local, reason = "Android fallback TLS: rust-clippy#13422"))]
	static CURRENT_TX: Cell<TxId> = const { Cell::new(TxId::ZERO) };
	#[cfg_attr(target_os = "android", expect(clippy::missing_const_for_thread_local, reason = "Android fallback TLS: rust-clippy#13422"))]
	static FLUSHING: Cell<bool> = const { Cell::new(false) };
	#[cfg_attr(target_os = "android", expect(clippy::missing_const_for_thread_local, reason = "Android fallback TLS: rust-clippy#13422"))]
	static HAS_PENDING: Cell<bool> = const { Cell::new(false) };
	static PENDING_IMMEDIATE: RefCell<VecDeque<Weak<dyn ScheduledEffect>>> =
		const { RefCell::new(VecDeque::new()) };
	static PENDING_EFFECTS: RefCell<VecDeque<Weak<dyn ScheduledEffect>>> =
		const { RefCell::new(VecDeque::new()) };
	#[cfg_attr(target_os = "android", expect(clippy::missing_const_for_thread_local, reason = "Android fallback TLS: rust-clippy#13422"))]
	static EVAL_STACK: RefCell<Vec<CycleStep>> = const { RefCell::new(Vec::new()) };
}

struct ObserverGuard {
	previous: Option<AnySubscriber>,
}

impl Drop for ObserverGuard {
	fn drop(&mut self) {
		ACTIVE_OBSERVER.with_borrow_mut(|slot| *slot = self.previous.take());
	}
}

struct UntrackGuard;

impl Drop for UntrackGuard {
	fn drop(&mut self) {
		UNTRACK_DEPTH.set(UNTRACK_DEPTH.get().saturating_sub(1));
	}
}

/// Installs `next` as the thread-local reactive observer for the duration of
/// `fun`.
pub(crate) fn with_active_observer<T>(next: Option<AnySubscriber>, fun: impl FnOnce() -> T) -> T {
	let previous = ACTIVE_OBSERVER.with_borrow_mut(|slot| std::mem::replace(slot, next));
	let _guard = ObserverGuard { previous };
	fun()
}

/// Returns whether a reactive observer is currently active on this thread,
/// without cloning its weak handle.
#[inline]
pub(crate) fn has_active_observer() -> bool {
	ACTIVE_OBSERVER.with_borrow(Option::is_some)
}

/// Returns the currently active observer, if any.
#[must_use]
pub fn current_observer() -> Option<AnySubscriber> {
	ACTIVE_OBSERVER.with_borrow(Clone::clone)
}

/// Returns the [`NodeId`] of the currently executing observer, if any.
#[must_use]
pub fn current_observer_id() -> Option<NodeId> {
	ACTIVE_OBSERVER.with_borrow(|obs| obs.as_ref().and_then(AnySubscriber::node_id))
}

/// Runs `fun` without tracking any reactive reads performed inside it.
pub fn untrack<T>(fun: impl FnOnce() -> T) -> T {
	UNTRACK_DEPTH.set(UNTRACK_DEPTH.get().saturating_add(1));
	let _untrack_guard = UntrackGuard;
	with_active_observer(None, fun)
}

/// Returns the active reactive transaction id on this thread.
#[must_use]
pub fn current_tx() -> TxId {
	CURRENT_TX.get()
}

/// Starts a fresh transaction if none is currently active in a batch, otherwise
/// reuses the batch's transaction id.
pub(crate) fn begin_write_tx() -> (TxId, bool) {
	if BATCH_DEPTH.get() > 0 {
		let tx = CURRENT_TX.get();

		if tx != TxId::ZERO {
			return (tx, false);
		}

		let fresh = TxId::next();
		CURRENT_TX.set(fresh);

		return (fresh, false);
	}

	let fresh = TxId::next();

	CURRENT_TX.set(fresh);
	(fresh, true)
}

/// Ends a single write outside a batch, flushing queued effects.
#[inline]
pub(crate) fn finish_write_tx(should_flush: bool) {
	if should_flush && HAS_PENDING.get() {
		flush_effects();
	}
}

/// RAII guard that increments `BATCH_DEPTH` for the duration of a [`batch`] or
/// subscriber notification fan-out, flushing pending effects when the outermost
/// guard drops without unwinding.
pub(crate) struct BatchGuard;

impl BatchGuard {
	#[inline]
	#[must_use]
	pub(crate) fn enter() -> Self {
		BATCH_DEPTH.set(BATCH_DEPTH.get().saturating_add(1));
		Self
	}
}

impl Drop for BatchGuard {
	fn drop(&mut self) {
		let next_depth = BATCH_DEPTH.get().saturating_sub(1);
		BATCH_DEPTH.set(next_depth);

		if next_depth == 0 && HAS_PENDING.get() && !std::thread::panicking() {
			flush_effects();
		}
	}
}

/// Batches multiple signal writes so subscribed effects flush once when `fun`
/// finishes.
pub fn batch<T>(fun: impl FnOnce() -> T) -> T {
	if BATCH_DEPTH.get() == 0 {
		CURRENT_TX.set(TxId::next());
	}

	let _guard = BatchGuard::enter();
	fun()
}

/// Queues a scheduled effect to run when the current write or [`batch`]
/// settles.
pub(crate) fn schedule_effect(effect: Weak<dyn ScheduledEffect>, immediate: bool) {
	HAS_PENDING.set(true);

	if immediate {
		PENDING_IMMEDIATE.with_borrow_mut(|queue| queue.push_back(effect));

		if BATCH_DEPTH.get() == 0 && !FLUSHING.get() {
			flush_effects();
		}
	} else {
		PENDING_EFFECTS.with_borrow_mut(|queue| queue.push_back(effect));
	}
}

struct FlushGuard;

impl Drop for FlushGuard {
	fn drop(&mut self) {
		FLUSHING.set(false);
	}
}

/// Flushes all pending effects synchronously, detecting infinite reactive
/// loops.
pub fn flush_effects() {
	if FLUSHING.get() || BATCH_DEPTH.get() > 0 || !HAS_PENDING.get() {
		return;
	}

	FLUSHING.set(true);
	let _guard = FlushGuard;

	let mut total_runs = 0_usize;
	// Lazily populated only if a flush exceeds `MAX_FLUSH_PASSES` total effect
	// executions, so large legitimate batches of >100 distinct effects succeed
	// while any single effect re-triggering past `MAX_FLUSH_PASSES` still
	// panics as an infinite loop. Uses a sorted Vec instead of HashMap to avoid
	// pulling a dedicated HashMap monomorphization into Wasm bundles.
	let mut per_node_runs: Vec<(NodeId, usize)> = Vec::new();
	let mut trace: Vec<CycleStep> = Vec::new();

	loop {
		let next = PENDING_IMMEDIATE
			.with_borrow_mut(VecDeque::pop_front)
			.or_else(|| PENDING_EFFECTS.with_borrow_mut(VecDeque::pop_front));

		let Some(weak) = next else {
			HAS_PENDING.set(false);
			break;
		};
		let Some(effect) = weak.upgrade() else {
			continue;
		};

		total_runs += 1;

		if total_runs > MAX_FLUSH_PASSES {
			let node_id = effect.node_id();

			let node_runs = match per_node_runs.binary_search_by_key(&node_id, |(id, _)| *id) {
				Ok(index) => {
					per_node_runs[index].1 += 1;
					per_node_runs[index].1
				}
				Err(index) => {
					per_node_runs.insert(index, (node_id, 1));
					1
				}
			};

			if node_runs > MAX_FLUSH_PASSES.saturating_sub(16) {
				trace.push(CycleStep {
					node: node_id,
					kind: effect.node_kind(),
					defined_at: effect.defined_at().map(SourceSite::from_location),
				});
			}

			if node_runs > MAX_FLUSH_PASSES {
				PENDING_IMMEDIATE.with_borrow_mut(VecDeque::clear);
				PENDING_EFFECTS.with_borrow_mut(VecDeque::clear);
				HAS_PENDING.set(false);
				report_cycle(&trace, "infinite reactive effect loop");
			}
		}

		let tx = CURRENT_TX.get();
		effect.run_scheduled(tx);
	}
}

/// Guard pushed while evaluating a memo to detect cyclic dependencies (`A -> B
/// -> A`).
pub(crate) struct EvalGuard;

impl Drop for EvalGuard {
	fn drop(&mut self) {
		EVAL_STACK.with_borrow_mut(Vec::pop);
	}
}

/// Enters memo evaluation, panicking with a full causal cycle report if `node`
/// is already active on this thread's evaluation stack.
pub(crate) fn enter_eval(
	node: NodeId,
	kind: NodeKind,
	defined_at: Option<&'static Location<'static>>,
) -> EvalGuard {
	let step = CycleStep {
		node,
		kind,
		defined_at: defined_at.map(SourceSite::from_location),
	};
	let cycle: Option<Vec<CycleStep>> = EVAL_STACK.with_borrow_mut(|stack| {
		if let Some(pos) = stack.iter().position(|existing| existing.node == node) {
			let mut cycle = stack[pos..].to_vec();
			cycle.push(step.clone());
			return Some(cycle);
		}
		if stack.len() >= MAX_EVAL_DEPTH {
			let mut cycle = stack.clone();
			cycle.push(step.clone());
			return Some(cycle);
		}

		stack.push(step);
		None
	});

	if let Some(steps) = cycle {
		report_cycle(&steps, "reactive dependency cycle");
	}

	EvalGuard
}

#[cold]
fn report_cycle(steps: &[CycleStep], label: &'static str) -> ! {
	observer::emit_cycle_detected(steps);
	flight_recorder::record(
		FlightEventKind::CycleDetected,
		current_tx(),
		steps.first().map(|s| s.node),
		None,
		Some(label),
	);
	let mut msg = format!("{label} detected ({} steps):\n", steps.len());

	for step in steps {
		match &step.defined_at {
			Some(site) => {
				let _ = writeln!(msg, "  -> {} ({}) @ {site}", step.kind, step.node);
			}
			None => {
				let _ = writeln!(msg, "  -> {} ({})", step.kind, step.node);
			}
		}
	}

	panic!("{msg}");
}

/// Records an edge between `source` and the active observer (if any).
///
/// `any_source` is a trait object so that one copy of this function serves
/// every signal and memo type.
pub(crate) fn track_source(source: &dyn Source, any_source: &dyn Fn() -> AnySource) {
	if let Some(subscriber) = current_observer() {
		let needs_subscribe = subscriber.track_source_edge(any_source());

		if observer::has_observer() {
			let src_id = source.node_id();

			if let Some(sub_id) = subscriber.node_id() {
				observer::emit_subscribed(src_id, sub_id);
			}
		}

		if needs_subscribe {
			source.add_subscriber(subscriber);
		}
	} else {
		let _ = (source, any_source);
	}
}

/// Measures execution duration cleanly off `wasm32` (`Instant::now` panics on
/// `wasm32-unknown-unknown`).
#[cfg(not(target_arch = "wasm32"))]
pub(crate) struct Timer(std::time::Instant);

#[cfg(not(target_arch = "wasm32"))]
impl Timer {
	#[inline]
	pub(crate) fn start() -> Self {
		Self(std::time::Instant::now())
	}

	#[inline]
	pub(crate) fn elapsed_ns(self) -> u64 {
		u64::try_from(self.0.elapsed().as_nanos()).unwrap_or(u64::MAX)
	}
}

/// No-op timer on `wasm32-unknown-unknown` where `std::time::Instant::now` is
/// unavailable.
#[cfg(target_arch = "wasm32")]
pub(crate) struct Timer;

#[cfg(target_arch = "wasm32")]
impl Timer {
	#[inline]
	pub(crate) const fn start() -> Self {
		Self
	}

	#[inline]
	#[allow(clippy::unused_self)]
	pub(crate) const fn elapsed_ns(self) -> u64 {
		0
	}
}

/// Compact inline-first list storing zero or one item without heap allocation
/// and preserving `Vec` capacity when cleared after spilling.
///
/// Most reactive nodes carry 0–1 subscribers or sources; storing one item
/// inline keeps the enum the exact size of `Vec<T>` (no memory bloat per
/// signal/memo/effect) and avoids heap churn on single-edge writes while
/// emitting minimal Wasm code (no array bounds checks).
#[derive(Clone, Default)]
pub(crate) enum SmallList<T> {
	#[default]
	Empty,
	One(T),
	Many(Vec<T>),
}

impl<T> SmallList<T> {
	#[inline]
	pub(crate) const fn new() -> Self {
		Self::Empty
	}

	#[inline]
	pub(crate) fn is_empty(&self) -> bool {
		match self {
			Self::Empty => true,
			Self::One(_) => false,
			Self::Many(vec) => vec.is_empty(),
		}
	}

	#[inline]
	pub(crate) fn len(&self) -> usize {
		match self {
			Self::Empty => 0,
			Self::One(_) => 1,
			Self::Many(vec) => vec.len(),
		}
	}

	#[inline]
	pub(crate) fn as_slice(&self) -> &[T] {
		match self {
			Self::Empty => &[],
			Self::One(item) => std::slice::from_ref(item),
			Self::Many(vec) => vec.as_slice(),
		}
	}

	pub(crate) fn push(&mut self, value: T) {
		match self {
			Self::Empty => *self = Self::One(value),
			Self::One(_) => self.spill_and_push(value),
			Self::Many(vec) => vec.push(value),
		}
	}

	#[cold]
	#[inline(never)]
	fn spill_and_push(&mut self, value: T) {
		let prev = std::mem::replace(self, Self::Empty);

		if let Self::One(first) = prev {
			*self = Self::Many(vec![first, value]);
		}
	}

	#[inline]
	pub(crate) fn any(&self, pred: impl FnMut(&T) -> bool) -> bool {
		self.as_slice().iter().any(pred)
	}

	pub(crate) fn retain(&mut self, mut keep: impl FnMut(&T) -> bool) {
		match self {
			Self::Empty => {}
			Self::One(item) => {
				if !keep(item) {
					*self = Self::Empty;
				}
			}
			Self::Many(vec) => vec.retain(keep),
		}
	}

	pub(crate) fn clear(&mut self) {
		match self {
			Self::Empty => {}
			Self::One(_) => *self = Self::Empty,
			Self::Many(vec) => vec.clear(),
		}
	}
}

pub(crate) enum SmallListIntoIter<T> {
	Empty,
	One(Option<T>),
	Many(std::vec::IntoIter<T>),
}

impl<T> Iterator for SmallListIntoIter<T> {
	type Item = T;

	fn next(&mut self) -> Option<Self::Item> {
		match self {
			Self::Empty => None,
			Self::One(slot) => slot.take(),
			Self::Many(iter) => iter.next(),
		}
	}
}

impl<T> IntoIterator for SmallList<T> {
	type Item = T;
	type IntoIter = SmallListIntoIter<T>;

	fn into_iter(self) -> Self::IntoIter {
		match self {
			Self::Empty => SmallListIntoIter::Empty,
			Self::One(item) => SmallListIntoIter::One(Some(item)),
			Self::Many(vec) => SmallListIntoIter::Many(vec.into_iter()),
		}
	}
}

/// Shared subscriber list helper used by signals, triggers, and memos.
#[derive(Default)]
pub(crate) struct SubscriberSet {
	subscribers: EdgeList<AnySubscriber>,
}

impl SubscriberSet {
	#[inline]
	pub(crate) fn is_empty(&self) -> bool {
		self.subscribers.is_empty()
	}

	pub(crate) fn add(&mut self, subscriber: AnySubscriber) {
		self.subscribers.insert(subscriber);
	}

	pub(crate) fn remove(&mut self, source_id: NodeId, subscriber: &AnySubscriber) {
		if self.subscribers.remove(subscriber)
			&& observer::has_observer()
			&& let Some(sub_id) = subscriber.node_id()
		{
			observer::emit_unsubscribed(source_id, sub_id);
		}
	}

	pub(crate) fn clear(&mut self, source_id: NodeId) {
		if observer::has_observer() {
			self.subscribers.for_each(|sub| {
				if let Some(sub_id) = sub.node_id() {
					observer::emit_unsubscribed(source_id, sub_id);
				}
			});
		}

		self.subscribers.clear();
	}

	/// Clones live subscribers and prunes dropped weak references without heap
	/// allocation for zero or one subscriber.
	pub(crate) fn snapshot_live(&mut self) -> SmallList<AnySubscriber> {
		if self.subscribers.is_empty() {
			return SmallList::Empty;
		}

		self.subscribers.retain(|sub| sub.1.strong_count() > 0);
		self.subscribers.snapshot()
	}
}

/// The sources a [`Subscriber`] has read, each once, for a renderer that
/// implements one.
#[derive(Default)]
pub struct SourceSet(EdgeList<AnySource>);

impl SourceSet {
	/// Records `source`. Returns whether it was not recorded yet.
	pub fn insert(&mut self, source: AnySource) -> bool {
		self.0.insert(source)
	}

	/// How many sources were read.
	#[must_use]
	pub fn len(&self) -> usize {
		self.0.len()
	}

	/// Whether nothing was read.
	#[must_use]
	pub fn is_empty(&self) -> bool {
		self.0.is_empty()
	}

	/// Takes the sources out, to unsubscribe from each of them without
	/// holding on to the set.
	pub fn take(&mut self) -> impl Iterator<Item = AnySource> + use<> {
		self.0.take().into_iter()
	}
}

/// Convenience helper: builds an [`AnySource`] from an `Arc<T>`.
pub(crate) fn arc_as_any_source<T: Source + 'static>(arc: &Arc<T>) -> AnySource {
	let weak = Arc::downgrade(arc);
	AnySource(
		Arc::as_ptr(arc) as usize,
		weak as Weak<dyn Source + Send + Sync>,
	)
}
