//! Fine-grained reactive triggers and read/write signals.
//!
//! All signal storage uses a `RwLock` with recursive reads (see `sync`) and
//! drop-outside-lock writes, so concurrent reads and writes across SSR worker
//! threads block briefly rather than panicking with spurious disposal errors.

use std::fmt;
use std::marker::PhantomData;
use std::mem;
use std::panic::Location;
use std::sync::Arc;

use crate::flight_recorder;
use crate::flight_recorder::FlightEventKind;
use crate::graph;
use crate::graph::AnySubscriber;
use crate::graph::ReactiveNode;
use crate::graph::Source;
use crate::graph::SubscriberSet;
use crate::graph::ToAnySource;
use crate::graph::arc_as_any_source;
use crate::id::NodeId;
use crate::id::NodeKind;
use crate::id::caller_location;
use crate::observer;
use crate::owner::ArenaKey;
use crate::owner::arena_defined_at;
use crate::owner::arena_dispose;
use crate::owner::arena_get;
use crate::owner::arena_insert;
use crate::owner::arena_is_alive;
use crate::owner::panic_use_after_dispose;
use crate::sync::Mutex;
use crate::sync::RwLock;
use crate::traits::DefinedAt;
use crate::traits::Dispose;
use crate::traits::Get;
use crate::traits::GetUntracked;
use crate::traits::Notify;
use crate::traits::Set;
use crate::traits::Track;
use crate::traits::Update;
use crate::traits::With;
use crate::traits::WithUntracked;

// ---------------------------------------------------------------------------
// Shared non-generic signal/trigger subscriber graph
// ---------------------------------------------------------------------------
/// Non-generic subscriber bookkeeping shared by [`TriggerInner`] and every
/// `SignalInner<T>` so graph notifications and subscription updates compile
/// once rather than once per signal value type `T`.
struct SignalGraph {
	id: NodeId,
	defined_at: Option<&'static Location<'static>>,
	has_subscribers: std::sync::atomic::AtomicBool,
	subscribers: Mutex<SubscriberSet>,
}

impl SignalGraph {
	fn new(id: NodeId, defined_at: Option<&'static Location<'static>>) -> Self {
		Self {
			id,
			defined_at,
			has_subscribers: std::sync::atomic::AtomicBool::new(false),
			subscribers: Mutex::new(SubscriberSet::default()),
		}
	}

	fn notify_write(&self, caller: Option<&'static Location<'static>>) {
		let (tx, should_flush) = graph::begin_write_tx();
		observer::emit_set(self.id, tx, caller);
		flight_recorder::record(FlightEventKind::SignalSet, tx, Some(self.id), caller, None);

		if !self
			.has_subscribers
			.load(std::sync::atomic::Ordering::Acquire)
		{
			graph::finish_write_tx(should_flush);

			return;
		}
		let subs = {
			let mut guard = self.subscribers.lock();
			let subs = guard.snapshot_live();
			if subs.is_empty() {
				self.has_subscribers
					.store(false, std::sync::atomic::Ordering::Release);
			}

			subs
		};

		if !subs.is_empty() {
			let _batch = graph::BatchGuard::enter();

			for sub in subs {
				sub.mark_dirty();
			}
		}

		graph::finish_write_tx(should_flush);
	}

	fn mark_subscribers_check(&self) {
		if !self
			.has_subscribers
			.load(std::sync::atomic::Ordering::Acquire)
		{
			return;
		}
		let subs = {
			let mut guard = self.subscribers.lock();
			let subs = guard.snapshot_live();
			if subs.is_empty() {
				self.has_subscribers
					.store(false, std::sync::atomic::Ordering::Release);
			}

			subs
		};

		if !subs.is_empty() {
			let _batch = graph::BatchGuard::enter();

			for sub in subs {
				sub.mark_check();
			}
		}
	}

	fn add_subscriber(&self, subscriber: AnySubscriber) {
		let mut guard = self.subscribers.lock();
		guard.add(subscriber);
		self.has_subscribers
			.store(true, std::sync::atomic::Ordering::Release);
	}

	fn remove_subscriber(&self, subscriber: &AnySubscriber) {
		let mut guard = self.subscribers.lock();
		guard.remove(self.id, subscriber);

		if guard.is_empty() {
			self.has_subscribers
				.store(false, std::sync::atomic::Ordering::Release);
		}
	}

	fn clear_subscribers(&self) {
		let mut guard = self.subscribers.lock();
		guard.clear(self.id);
		self.has_subscribers
			.store(false, std::sync::atomic::Ordering::Release);
	}
}

// ---------------------------------------------------------------------------
// Trigger / ArcTrigger
// ---------------------------------------------------------------------------
struct TriggerInner {
	graph: SignalGraph,
}

impl ReactiveNode for TriggerInner {
	fn node_id(&self) -> NodeId {
		self.graph.id
	}

	fn node_kind(&self) -> NodeKind {
		NodeKind::Trigger
	}

	fn node_defined_at(&self) -> Option<&'static Location<'static>> {
		self.graph.defined_at
	}

	fn mark_dirty(&self) {}

	fn mark_check(&self) {}

	fn mark_subscribers_check(&self) {
		self.graph.mark_subscribers_check();
	}

	fn update_if_necessary(&self) -> bool {
		false
	}
}

impl Source for TriggerInner {
	fn add_subscriber(&self, subscriber: AnySubscriber) {
		self.graph.add_subscriber(subscriber);
	}

	fn remove_subscriber(&self, subscriber: &AnySubscriber) {
		self.graph.remove_subscriber(subscriber);
	}

	fn clear_subscribers(&self) {
		self.graph.clear_subscribers();
	}
}

/// Reference-counted valueless reactive trigger.
#[derive(Clone)]
pub struct ArcTrigger {
	inner: Arc<TriggerInner>,
}

impl ArcTrigger {
	/// Creates a new reference-counted trigger.
	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	#[must_use]
	pub fn new() -> Self {
		let id = NodeId::next();
		let loc = caller_location();
		observer::emit_created(id, NodeKind::Trigger, loc, None);
		Self {
			inner: Arc::new(TriggerInner {
				graph: SignalGraph::new(id, loc),
			}),
		}
	}

	/// Stable node id.
	#[must_use]
	pub fn id(&self) -> NodeId {
		self.inner.graph.id
	}
}

impl Default for ArcTrigger {
	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn default() -> Self {
		Self::new()
	}
}

impl fmt::Debug for ArcTrigger {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.debug_tuple("ArcTrigger")
			.field(&self.inner.graph.id)
			.finish()
	}
}

impl DefinedAt for ArcTrigger {
	fn defined_at(&self) -> Option<&'static Location<'static>> {
		self.inner.graph.defined_at
	}
}

impl ToAnySource for ArcTrigger {
	fn to_any_source(&self) -> graph::AnySource {
		arc_as_any_source(&self.inner)
	}
}

impl Track for ArcTrigger {
	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn track(&self) {
		graph::track_source(self.inner.as_ref(), &|| arc_as_any_source(&self.inner));
	}
}

impl Notify for ArcTrigger {
	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn notify(&self) {
		self.inner.graph.notify_write(caller_location());
	}
}

/// Arena-owned `Copy` reactive trigger.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Trigger {
	key: ArenaKey,
}

impl Trigger {
	/// Creates a new arena-owned trigger attached to the current
	/// [`crate::Owner`].
	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	#[must_use]
	pub fn new() -> Self {
		let id = NodeId::next();
		let loc = caller_location();
		let inner = Arc::new(TriggerInner {
			graph: SignalGraph::new(id, loc),
		});
		let key = arena_insert(id, NodeKind::Trigger, loc, inner);
		Self { key }
	}

	/// Stable node id.
	#[must_use]
	pub fn id(self) -> NodeId {
		crate::owner::arena_node_id(self.key)
	}
}

impl Default for Trigger {
	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn default() -> Self {
		Self::new()
	}
}

impl fmt::Debug for Trigger {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.debug_tuple("Trigger").field(&self.id()).finish()
	}
}

impl DefinedAt for Trigger {
	fn defined_at(&self) -> Option<&'static Location<'static>> {
		arena_defined_at(self.key)
	}
}

impl Track for Trigger {
	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn track(&self) {
		if let Some(inner) = arena_get::<TriggerInner>(self.key) {
			graph::track_source(inner.as_ref(), &|| arc_as_any_source(&inner));
		}
	}
}

impl Notify for Trigger {
	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn notify(&self) {
		let Some(inner) = arena_get::<TriggerInner>(self.key) else {
			return;
		};
		inner.graph.notify_write(caller_location());
	}
}

impl Dispose for Trigger {
	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn dispose(self) {
		arena_dispose(self.key);
	}

	fn is_disposed(&self) -> bool {
		!arena_is_alive(self.key)
	}
}

// ---------------------------------------------------------------------------
// ArcRwSignal / ArcReadSignal / ArcWriteSignal
// ---------------------------------------------------------------------------
pub(crate) struct SignalInner<T> {
	graph: SignalGraph,
	value: RwLock<T>,
}

impl<T: Send + Sync + 'static> SignalInner<T> {
	fn new(value: T, id: NodeId, defined_at: Option<&'static Location<'static>>) -> Arc<Self> {
		Arc::new(Self {
			graph: SignalGraph::new(id, defined_at),
			value: RwLock::new(value),
		})
	}

	#[inline]
	fn id(&self) -> NodeId {
		self.graph.id
	}

	#[inline]
	fn defined_at(&self) -> Option<&'static Location<'static>> {
		self.graph.defined_at
	}

	#[inline]
	fn notify_write(&self, caller: Option<&'static Location<'static>>) {
		self.graph.notify_write(caller);
	}
}

impl<T: Send + Sync + 'static> ReactiveNode for SignalInner<T> {
	fn node_id(&self) -> NodeId {
		self.graph.id
	}

	fn node_kind(&self) -> NodeKind {
		NodeKind::Signal
	}

	fn node_defined_at(&self) -> Option<&'static Location<'static>> {
		self.graph.defined_at
	}

	fn mark_dirty(&self) {}

	fn mark_check(&self) {}

	fn mark_subscribers_check(&self) {
		self.graph.mark_subscribers_check();
	}

	fn update_if_necessary(&self) -> bool {
		false
	}
}

impl<T: Send + Sync + 'static> Source for SignalInner<T> {
	fn add_subscriber(&self, subscriber: AnySubscriber) {
		self.graph.add_subscriber(subscriber);
	}

	fn remove_subscriber(&self, subscriber: &AnySubscriber) {
		self.graph.remove_subscriber(subscriber);
	}

	fn clear_subscribers(&self) {
		self.graph.clear_subscribers();
	}
}

/// Reference-counted read-write signal.
///
/// Lives as long as any clone of it (or its split read/write halves) exists.
/// Thread-safe under concurrent SSR reads and background writes.
pub struct ArcRwSignal<T> {
	inner: Arc<SignalInner<T>>,
}

impl<T> Clone for ArcRwSignal<T> {
	fn clone(&self) -> Self {
		Self {
			inner: Arc::clone(&self.inner),
		}
	}
}

impl<T: Send + Sync + 'static> ArcRwSignal<T> {
	/// Creates a new reference-counted signal holding `value`.
	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	#[must_use]
	pub fn new(value: T) -> Self {
		let id = NodeId::next();
		let loc = caller_location();
		observer::emit_created(id, NodeKind::Signal, loc, None);
		Self {
			inner: SignalInner::new(value, id, loc),
		}
	}

	/// Stable node id.
	#[must_use]
	pub fn id(&self) -> NodeId {
		self.inner.id()
	}

	/// Splits into separate read-only and write-only handles.
	#[must_use]
	pub fn split(&self) -> (ArcReadSignal<T>, ArcWriteSignal<T>) {
		(self.read_only(), self.write_only())
	}

	/// Returns a read-only handle to this signal.
	#[must_use]
	pub fn read_only(&self) -> ArcReadSignal<T> {
		ArcReadSignal {
			inner: Arc::clone(&self.inner),
		}
	}

	/// Returns a write-only handle to this signal.
	#[must_use]
	pub fn write_only(&self) -> ArcWriteSignal<T> {
		ArcWriteSignal {
			inner: Arc::clone(&self.inner),
		}
	}
}

impl<T: Default + Send + Sync + 'static> Default for ArcRwSignal<T> {
	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn default() -> Self {
		Self::new(T::default())
	}
}

impl<T: fmt::Debug + Send + Sync + 'static> fmt::Debug for ArcRwSignal<T> {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.debug_struct("ArcRwSignal")
			.field("id", &self.inner.id())
			.field("value", &*self.inner.value.read_recursive())
			.finish()
	}
}

impl<T: Send + Sync + 'static> DefinedAt for ArcRwSignal<T> {
	fn defined_at(&self) -> Option<&'static Location<'static>> {
		self.inner.defined_at()
	}
}

impl<T: Send + Sync + 'static> ToAnySource for ArcRwSignal<T> {
	fn to_any_source(&self) -> graph::AnySource {
		arc_as_any_source(&self.inner)
	}
}

impl<T: Send + Sync + 'static> Track for ArcRwSignal<T> {
	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn track(&self) {
		graph::track_source(self.inner.as_ref(), &|| arc_as_any_source(&self.inner));
	}
}

impl<T: Send + Sync + 'static> Notify for ArcRwSignal<T> {
	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn notify(&self) {
		self.inner.notify_write(caller_location());
	}
}

impl<T: Send + Sync + 'static> WithUntracked for ArcRwSignal<T> {
	type Value = T;

	fn try_with_untracked<U>(&self, fun: impl FnOnce(&Self::Value) -> U) -> Option<U> {
		Some(fun(&self.inner.value.read_recursive()))
	}

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn with_untracked<U>(&self, fun: impl FnOnce(&Self::Value) -> U) -> U {
		fun(&self.inner.value.read_recursive())
	}
}

impl<T: Send + Sync + 'static> With for ArcRwSignal<T> {
	type Value = T;

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn try_with<U>(&self, fun: impl FnOnce(&Self::Value) -> U) -> Option<U> {
		self.track();
		Some(fun(&self.inner.value.read_recursive()))
	}

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn with<U>(&self, fun: impl FnOnce(&Self::Value) -> U) -> U {
		self.track();
		fun(&self.inner.value.read_recursive())
	}
}

impl<T: Clone + Send + Sync + 'static> GetUntracked for ArcRwSignal<T> {
	type Value = T;

	fn try_get_untracked(&self) -> Option<Self::Value> {
		Some(self.inner.value.read_recursive().clone())
	}

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn get_untracked(&self) -> Self::Value {
		self.inner.value.read_recursive().clone()
	}
}

impl<T: Clone + Send + Sync + 'static> Get for ArcRwSignal<T> {
	type Value = T;

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn try_get(&self) -> Option<Self::Value> {
		self.track();
		Some(self.inner.value.read_recursive().clone())
	}

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn get(&self) -> Self::Value {
		self.track();
		self.inner.value.read_recursive().clone()
	}
}

impl<T: Send + Sync + 'static> Set for ArcRwSignal<T> {
	type Value = T;

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn set(&self, value: Self::Value) {
		let previous = {
			let mut guard = self.inner.value.write();
			mem::replace(&mut *guard, value)
		};
		drop(previous);
		self.inner.notify_write(caller_location());
	}

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn try_set(&self, value: Self::Value) -> Option<Self::Value> {
		self.set(value);
		None
	}
}

impl<T: Send + Sync + 'static> Update for ArcRwSignal<T> {
	type Value = T;

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn update(&self, fun: impl FnOnce(&mut Self::Value)) {
		{
			let mut guard = self.inner.value.write();
			fun(&mut *guard);
		}
		self.inner.notify_write(caller_location());
	}

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn try_update<U>(&self, fun: impl FnOnce(&mut Self::Value) -> U) -> Option<U> {
		let out = {
			let mut guard = self.inner.value.write();
			fun(&mut *guard)
		};
		self.inner.notify_write(caller_location());
		Some(out)
	}

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn maybe_update(&self, fun: impl FnOnce(&mut Self::Value) -> bool) -> bool {
		let changed = {
			let mut guard = self.inner.value.write();
			fun(&mut *guard)
		};

		if changed {
			self.inner.notify_write(caller_location());
		}

		changed
	}
}

/// Reference-counted read-only handle to an [`ArcRwSignal`].
pub struct ArcReadSignal<T> {
	inner: Arc<SignalInner<T>>,
}

impl<T> Clone for ArcReadSignal<T> {
	fn clone(&self) -> Self {
		Self {
			inner: Arc::clone(&self.inner),
		}
	}
}

impl<T: Send + Sync + 'static> ArcReadSignal<T> {
	/// Stable node id.
	#[must_use]
	pub fn id(&self) -> NodeId {
		self.inner.id()
	}
}

impl<T: fmt::Debug + Send + Sync + 'static> fmt::Debug for ArcReadSignal<T> {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.debug_struct("ArcReadSignal")
			.field("id", &self.inner.id())
			.field("value", &*self.inner.value.read_recursive())
			.finish()
	}
}

impl<T: Send + Sync + 'static> DefinedAt for ArcReadSignal<T> {
	fn defined_at(&self) -> Option<&'static Location<'static>> {
		self.inner.defined_at()
	}
}

impl<T: Send + Sync + 'static> Track for ArcReadSignal<T> {
	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn track(&self) {
		graph::track_source(self.inner.as_ref(), &|| arc_as_any_source(&self.inner));
	}
}

impl<T: Send + Sync + 'static> WithUntracked for ArcReadSignal<T> {
	type Value = T;

	fn try_with_untracked<U>(&self, fun: impl FnOnce(&Self::Value) -> U) -> Option<U> {
		Some(fun(&self.inner.value.read_recursive()))
	}

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn with_untracked<U>(&self, fun: impl FnOnce(&Self::Value) -> U) -> U {
		fun(&self.inner.value.read_recursive())
	}
}

impl<T: Send + Sync + 'static> With for ArcReadSignal<T> {
	type Value = T;

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn try_with<U>(&self, fun: impl FnOnce(&Self::Value) -> U) -> Option<U> {
		self.track();
		Some(fun(&self.inner.value.read_recursive()))
	}

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn with<U>(&self, fun: impl FnOnce(&Self::Value) -> U) -> U {
		self.track();
		fun(&self.inner.value.read_recursive())
	}
}

impl<T: Clone + Send + Sync + 'static> GetUntracked for ArcReadSignal<T> {
	type Value = T;

	fn try_get_untracked(&self) -> Option<Self::Value> {
		Some(self.inner.value.read_recursive().clone())
	}

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn get_untracked(&self) -> Self::Value {
		self.inner.value.read_recursive().clone()
	}
}

impl<T: Clone + Send + Sync + 'static> Get for ArcReadSignal<T> {
	type Value = T;

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn try_get(&self) -> Option<Self::Value> {
		self.track();
		Some(self.inner.value.read_recursive().clone())
	}

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn get(&self) -> Self::Value {
		self.track();
		self.inner.value.read_recursive().clone()
	}
}

impl<T: Send + Sync + 'static> From<ArcRwSignal<T>> for ArcReadSignal<T> {
	fn from(signal: ArcRwSignal<T>) -> Self {
		signal.read_only()
	}
}

/// Reference-counted write-only handle to an [`ArcRwSignal`].
pub struct ArcWriteSignal<T> {
	inner: Arc<SignalInner<T>>,
}

impl<T> Clone for ArcWriteSignal<T> {
	fn clone(&self) -> Self {
		Self {
			inner: Arc::clone(&self.inner),
		}
	}
}

impl<T: Send + Sync + 'static> ArcWriteSignal<T> {
	/// Stable node id.
	#[must_use]
	pub fn id(&self) -> NodeId {
		self.inner.id()
	}
}

impl<T: Send + Sync + 'static> fmt::Debug for ArcWriteSignal<T> {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.debug_tuple("ArcWriteSignal")
			.field(&self.inner.id())
			.finish()
	}
}

impl<T: Send + Sync + 'static> DefinedAt for ArcWriteSignal<T> {
	fn defined_at(&self) -> Option<&'static Location<'static>> {
		self.inner.defined_at()
	}
}

impl<T: Send + Sync + 'static> Notify for ArcWriteSignal<T> {
	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn notify(&self) {
		self.inner.notify_write(caller_location());
	}
}

impl<T: Send + Sync + 'static> Set for ArcWriteSignal<T> {
	type Value = T;

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn set(&self, value: Self::Value) {
		let previous = {
			let mut guard = self.inner.value.write();
			mem::replace(&mut *guard, value)
		};
		drop(previous);
		self.inner.notify_write(caller_location());
	}

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn try_set(&self, value: Self::Value) -> Option<Self::Value> {
		self.set(value);
		None
	}
}

impl<T: Send + Sync + 'static> Update for ArcWriteSignal<T> {
	type Value = T;

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn update(&self, fun: impl FnOnce(&mut Self::Value)) {
		{
			let mut guard = self.inner.value.write();
			fun(&mut *guard);
		}
		self.inner.notify_write(caller_location());
	}

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn try_update<U>(&self, fun: impl FnOnce(&mut Self::Value) -> U) -> Option<U> {
		let out = {
			let mut guard = self.inner.value.write();
			fun(&mut *guard)
		};
		self.inner.notify_write(caller_location());
		Some(out)
	}

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn maybe_update(&self, fun: impl FnOnce(&mut Self::Value) -> bool) -> bool {
		let changed = {
			let mut guard = self.inner.value.write();
			fun(&mut *guard)
		};

		if changed {
			self.inner.notify_write(caller_location());
		}

		changed
	}
}

// ---------------------------------------------------------------------------
// Arena-owned Copy handles: RwSignal / ReadSignal / WriteSignal
// ---------------------------------------------------------------------------
/// Arena-owned `Copy` read-write signal tied to the current [`crate::Owner`].
pub struct RwSignal<T> {
	key: ArenaKey,
	_marker: PhantomData<fn() -> T>,
}

impl<T> Clone for RwSignal<T> {
	fn clone(&self) -> Self {
		*self
	}
}

impl<T> Copy for RwSignal<T> {}

impl<T> PartialEq for RwSignal<T> {
	fn eq(&self, other: &Self) -> bool {
		self.key == other.key
	}
}

impl<T> Eq for RwSignal<T> {}

impl<T> std::hash::Hash for RwSignal<T> {
	fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
		self.key.hash(state);
	}
}

impl<T: Send + Sync + 'static> RwSignal<T> {
	/// Creates a new arena-owned signal attached to the current
	/// [`crate::Owner`].
	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	#[must_use]
	pub fn new(value: T) -> Self {
		let id = NodeId::next();
		let loc = caller_location();
		let inner = SignalInner::new(value, id, loc);
		let key = arena_insert(id, NodeKind::Signal, loc, inner);
		Self {
			key,
			_marker: PhantomData,
		}
	}

	/// Stable node id.
	#[must_use]
	pub fn id(self) -> NodeId {
		crate::owner::arena_node_id(self.key)
	}

	/// Splits into separate `Copy` read and write handles.
	#[must_use]
	pub const fn split(self) -> (ReadSignal<T>, WriteSignal<T>) {
		(self.read_only(), self.write_only())
	}

	/// Returns a read-only `Copy` handle.
	#[must_use]
	pub const fn read_only(self) -> ReadSignal<T> {
		ReadSignal {
			key: self.key,
			_marker: PhantomData,
		}
	}

	/// Returns a write-only `Copy` handle.
	#[must_use]
	pub const fn write_only(self) -> WriteSignal<T> {
		WriteSignal {
			key: self.key,
			_marker: PhantomData,
		}
	}
}

impl<T: Default + Send + Sync + 'static> Default for RwSignal<T> {
	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn default() -> Self {
		Self::new(T::default())
	}
}

impl<T> fmt::Debug for RwSignal<T> {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.debug_tuple("RwSignal")
			.field(&crate::owner::arena_node_id(self.key))
			.finish()
	}
}

impl<T> DefinedAt for RwSignal<T> {
	fn defined_at(&self) -> Option<&'static Location<'static>> {
		arena_defined_at(self.key)
	}
}

impl<T: Send + Sync + 'static> Track for RwSignal<T> {
	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn track(&self) {
		if let Some(inner) = arena_get::<SignalInner<T>>(self.key) {
			graph::track_source(inner.as_ref(), &|| arc_as_any_source(&inner));
		}
	}
}

impl<T: Send + Sync + 'static> Notify for RwSignal<T> {
	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn notify(&self) {
		if let Some(inner) = arena_get::<SignalInner<T>>(self.key) {
			inner.notify_write(caller_location());
		}
	}
}

impl<T: Send + Sync + 'static> WithUntracked for RwSignal<T> {
	type Value = T;

	fn try_with_untracked<U>(&self, fun: impl FnOnce(&Self::Value) -> U) -> Option<U> {
		let inner = arena_get::<SignalInner<T>>(self.key)?;
		let guard = inner.value.read_recursive();
		Some(fun(&guard))
	}

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn with_untracked<U>(&self, fun: impl FnOnce(&Self::Value) -> U) -> U {
		let Some(inner) = arena_get::<SignalInner<T>>(self.key) else {
			panic_use_after_dispose(
				self.key,
				NodeKind::Signal,
				"with_untracked",
				caller_location(),
			);
		};
		let guard = inner.value.read_recursive();
		fun(&guard)
	}
}

impl<T: Send + Sync + 'static> With for RwSignal<T> {
	type Value = T;

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn try_with<U>(&self, fun: impl FnOnce(&Self::Value) -> U) -> Option<U> {
		let inner = arena_get::<SignalInner<T>>(self.key)?;
		graph::track_source(inner.as_ref(), &|| arc_as_any_source(&inner));
		let guard = inner.value.read_recursive();
		Some(fun(&guard))
	}

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn with<U>(&self, fun: impl FnOnce(&Self::Value) -> U) -> U {
		let Some(inner) = arena_get::<SignalInner<T>>(self.key) else {
			panic_use_after_dispose(self.key, NodeKind::Signal, "with", caller_location());
		};
		graph::track_source(inner.as_ref(), &|| arc_as_any_source(&inner));
		let guard = inner.value.read_recursive();
		fun(&guard)
	}
}

impl<T: Clone + Send + Sync + 'static> GetUntracked for RwSignal<T> {
	type Value = T;

	fn try_get_untracked(&self) -> Option<Self::Value> {
		let inner = arena_get::<SignalInner<T>>(self.key)?;
		Some(inner.value.read_recursive().clone())
	}

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn get_untracked(&self) -> Self::Value {
		let Some(inner) = arena_get::<SignalInner<T>>(self.key) else {
			panic_use_after_dispose(
				self.key,
				NodeKind::Signal,
				"get_untracked",
				caller_location(),
			);
		};
		inner.value.read_recursive().clone()
	}
}

impl<T: Clone + Send + Sync + 'static> Get for RwSignal<T> {
	type Value = T;

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn try_get(&self) -> Option<Self::Value> {
		let inner = arena_get::<SignalInner<T>>(self.key)?;
		graph::track_source(inner.as_ref(), &|| arc_as_any_source(&inner));
		Some(inner.value.read_recursive().clone())
	}

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn get(&self) -> Self::Value {
		let Some(inner) = arena_get::<SignalInner<T>>(self.key) else {
			panic_use_after_dispose(self.key, NodeKind::Signal, "get", caller_location());
		};
		graph::track_source(inner.as_ref(), &|| arc_as_any_source(&inner));
		inner.value.read_recursive().clone()
	}
}

impl<T: Send + Sync + 'static> Set for RwSignal<T> {
	type Value = T;

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn set(&self, value: Self::Value) {
		let Some(inner) = arena_get::<SignalInner<T>>(self.key) else {
			return;
		};
		let previous = {
			let mut guard = inner.value.write();
			mem::replace(&mut *guard, value)
		};
		drop(previous);
		inner.notify_write(caller_location());
	}

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn try_set(&self, value: Self::Value) -> Option<Self::Value> {
		let Some(inner) = arena_get::<SignalInner<T>>(self.key) else {
			return Some(value);
		};
		let previous = {
			let mut guard = inner.value.write();
			mem::replace(&mut *guard, value)
		};
		drop(previous);
		inner.notify_write(caller_location());
		None
	}
}

impl<T: Send + Sync + 'static> Update for RwSignal<T> {
	type Value = T;

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn update(&self, fun: impl FnOnce(&mut Self::Value)) {
		let Some(inner) = arena_get::<SignalInner<T>>(self.key) else {
			return;
		};
		{
			let mut guard = inner.value.write();
			fun(&mut *guard);
		}
		inner.notify_write(caller_location());
	}

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn try_update<U>(&self, fun: impl FnOnce(&mut Self::Value) -> U) -> Option<U> {
		let inner = arena_get::<SignalInner<T>>(self.key)?;
		let out = {
			let mut guard = inner.value.write();
			fun(&mut *guard)
		};
		inner.notify_write(caller_location());
		Some(out)
	}

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn maybe_update(&self, fun: impl FnOnce(&mut Self::Value) -> bool) -> bool {
		let Some(inner) = arena_get::<SignalInner<T>>(self.key) else {
			return false;
		};
		let changed = {
			let mut guard = inner.value.write();
			fun(&mut *guard)
		};

		if changed {
			inner.notify_write(caller_location());
		}

		changed
	}
}

impl<T: 'static> Dispose for RwSignal<T> {
	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn dispose(self) {
		arena_dispose(self.key);
	}

	fn is_disposed(&self) -> bool {
		!arena_is_alive(self.key)
	}
}

impl<T: Send + Sync + 'static> From<RwSignal<T>> for ArcRwSignal<T> {
	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn from(signal: RwSignal<T>) -> Self {
		let Some(inner) = arena_get::<SignalInner<T>>(signal.key) else {
			panic_use_after_dispose(
				signal.key,
				NodeKind::Signal,
				"From<RwSignal> for ArcRwSignal",
				caller_location(),
			);
		};
		Self { inner }
	}
}

/// Arena-owned `Copy` read-only signal handle.
pub struct ReadSignal<T> {
	key: ArenaKey,
	_marker: PhantomData<fn() -> T>,
}

impl<T> Clone for ReadSignal<T> {
	fn clone(&self) -> Self {
		*self
	}
}

impl<T> Copy for ReadSignal<T> {}

impl<T> PartialEq for ReadSignal<T> {
	fn eq(&self, other: &Self) -> bool {
		self.key == other.key
	}
}

impl<T> Eq for ReadSignal<T> {}

impl<T> std::hash::Hash for ReadSignal<T> {
	fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
		self.key.hash(state);
	}
}

impl<T> ReadSignal<T> {
	/// Stable node id.
	#[must_use]
	pub fn id(self) -> NodeId {
		crate::owner::arena_node_id(self.key)
	}
}

impl<T> fmt::Debug for ReadSignal<T> {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.debug_tuple("ReadSignal").field(&self.id()).finish()
	}
}

impl<T> DefinedAt for ReadSignal<T> {
	fn defined_at(&self) -> Option<&'static Location<'static>> {
		arena_defined_at(self.key)
	}
}

impl<T: Send + Sync + 'static> Track for ReadSignal<T> {
	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn track(&self) {
		if let Some(inner) = arena_get::<SignalInner<T>>(self.key) {
			graph::track_source(inner.as_ref(), &|| arc_as_any_source(&inner));
		}
	}
}

impl<T: Send + Sync + 'static> WithUntracked for ReadSignal<T> {
	type Value = T;

	fn try_with_untracked<U>(&self, fun: impl FnOnce(&Self::Value) -> U) -> Option<U> {
		let inner = arena_get::<SignalInner<T>>(self.key)?;
		let guard = inner.value.read_recursive();
		Some(fun(&guard))
	}

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn with_untracked<U>(&self, fun: impl FnOnce(&Self::Value) -> U) -> U {
		let Some(inner) = arena_get::<SignalInner<T>>(self.key) else {
			panic_use_after_dispose(
				self.key,
				NodeKind::Signal,
				"with_untracked",
				caller_location(),
			);
		};
		let guard = inner.value.read_recursive();
		fun(&guard)
	}
}

impl<T: Send + Sync + 'static> With for ReadSignal<T> {
	type Value = T;

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn try_with<U>(&self, fun: impl FnOnce(&Self::Value) -> U) -> Option<U> {
		let inner = arena_get::<SignalInner<T>>(self.key)?;
		graph::track_source(inner.as_ref(), &|| arc_as_any_source(&inner));
		let guard = inner.value.read_recursive();
		Some(fun(&guard))
	}

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn with<U>(&self, fun: impl FnOnce(&Self::Value) -> U) -> U {
		let Some(inner) = arena_get::<SignalInner<T>>(self.key) else {
			panic_use_after_dispose(self.key, NodeKind::Signal, "with", caller_location());
		};
		graph::track_source(inner.as_ref(), &|| arc_as_any_source(&inner));
		let guard = inner.value.read_recursive();
		fun(&guard)
	}
}

impl<T: Clone + Send + Sync + 'static> GetUntracked for ReadSignal<T> {
	type Value = T;

	fn try_get_untracked(&self) -> Option<Self::Value> {
		let inner = arena_get::<SignalInner<T>>(self.key)?;
		Some(inner.value.read_recursive().clone())
	}

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn get_untracked(&self) -> Self::Value {
		let Some(inner) = arena_get::<SignalInner<T>>(self.key) else {
			panic_use_after_dispose(
				self.key,
				NodeKind::Signal,
				"get_untracked",
				caller_location(),
			);
		};
		inner.value.read_recursive().clone()
	}
}

impl<T: Clone + Send + Sync + 'static> Get for ReadSignal<T> {
	type Value = T;

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn try_get(&self) -> Option<Self::Value> {
		let inner = arena_get::<SignalInner<T>>(self.key)?;
		graph::track_source(inner.as_ref(), &|| arc_as_any_source(&inner));
		Some(inner.value.read_recursive().clone())
	}

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn get(&self) -> Self::Value {
		let Some(inner) = arena_get::<SignalInner<T>>(self.key) else {
			panic_use_after_dispose(self.key, NodeKind::Signal, "get", caller_location());
		};
		graph::track_source(inner.as_ref(), &|| arc_as_any_source(&inner));
		inner.value.read_recursive().clone()
	}
}

impl<T: Send + Sync + 'static> From<RwSignal<T>> for ReadSignal<T> {
	fn from(signal: RwSignal<T>) -> Self {
		signal.read_only()
	}
}

/// Arena-owned `Copy` write-only signal handle.
pub struct WriteSignal<T> {
	key: ArenaKey,
	_marker: PhantomData<fn(T)>,
}

impl<T> Clone for WriteSignal<T> {
	fn clone(&self) -> Self {
		*self
	}
}

impl<T> Copy for WriteSignal<T> {}

impl<T> PartialEq for WriteSignal<T> {
	fn eq(&self, other: &Self) -> bool {
		self.key == other.key
	}
}

impl<T> Eq for WriteSignal<T> {}

impl<T> std::hash::Hash for WriteSignal<T> {
	fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
		self.key.hash(state);
	}
}

impl<T> WriteSignal<T> {
	/// Stable node id.
	#[must_use]
	pub fn id(self) -> NodeId {
		crate::owner::arena_node_id(self.key)
	}
}

impl<T> fmt::Debug for WriteSignal<T> {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.debug_tuple("WriteSignal").field(&self.id()).finish()
	}
}

impl<T> DefinedAt for WriteSignal<T> {
	fn defined_at(&self) -> Option<&'static Location<'static>> {
		arena_defined_at(self.key)
	}
}

impl<T: Send + Sync + 'static> Notify for WriteSignal<T> {
	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn notify(&self) {
		if let Some(inner) = arena_get::<SignalInner<T>>(self.key) {
			inner.notify_write(caller_location());
		}
	}
}

impl<T: Send + Sync + 'static> Set for WriteSignal<T> {
	type Value = T;

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn set(&self, value: Self::Value) {
		let Some(inner) = arena_get::<SignalInner<T>>(self.key) else {
			return;
		};
		let previous = {
			let mut guard = inner.value.write();
			mem::replace(&mut *guard, value)
		};
		drop(previous);
		inner.notify_write(caller_location());
	}

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn try_set(&self, value: Self::Value) -> Option<Self::Value> {
		let Some(inner) = arena_get::<SignalInner<T>>(self.key) else {
			return Some(value);
		};
		let previous = {
			let mut guard = inner.value.write();
			mem::replace(&mut *guard, value)
		};
		drop(previous);
		inner.notify_write(caller_location());
		None
	}
}

impl<T: Send + Sync + 'static> Update for WriteSignal<T> {
	type Value = T;

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn update(&self, fun: impl FnOnce(&mut Self::Value)) {
		let Some(inner) = arena_get::<SignalInner<T>>(self.key) else {
			return;
		};
		{
			let mut guard = inner.value.write();
			fun(&mut *guard);
		}
		inner.notify_write(caller_location());
	}

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn try_update<U>(&self, fun: impl FnOnce(&mut Self::Value) -> U) -> Option<U> {
		let inner = arena_get::<SignalInner<T>>(self.key)?;
		let out = {
			let mut guard = inner.value.write();
			fun(&mut *guard)
		};
		inner.notify_write(caller_location());
		Some(out)
	}

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn maybe_update(&self, fun: impl FnOnce(&mut Self::Value) -> bool) -> bool {
		let Some(inner) = arena_get::<SignalInner<T>>(self.key) else {
			return false;
		};
		let changed = {
			let mut guard = inner.value.write();
			fun(&mut *guard)
		};

		if changed {
			inner.notify_write(caller_location());
		}

		changed
	}
}

impl<T: Send + Sync + 'static> From<RwSignal<T>> for WriteSignal<T> {
	fn from(signal: RwSignal<T>) -> Self {
		signal.write_only()
	}
}

/// Creates a split `(ReadSignal<T>, WriteSignal<T>)` pair owned by the current
/// [`crate::Owner`].
#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
#[must_use]
pub fn signal<T: Send + Sync + 'static>(value: T) -> (ReadSignal<T>, WriteSignal<T>) {
	RwSignal::new(value).split()
}

// ---------------------------------------------------------------------------
// Type-erased read Signal<T>
// ---------------------------------------------------------------------------
type DerivedFn<T> = dyn Fn() -> T + Send + Sync;

/// A type-erased, `Copy`, read-only reactive signal that can wrap a static
/// value, [`ReadSignal`], [`RwSignal`], [`crate::Memo`], or derived closure.
pub struct Signal<T> {
	inner: SignalKind<T>,
}

enum SignalKind<T> {
	Stored(ArenaKey),
	Read(ReadSignal<T>),
	Derived(ArenaKey),
}

impl<T> Clone for Signal<T> {
	fn clone(&self) -> Self {
		*self
	}
}

impl<T> Copy for Signal<T> {}

impl<T> Clone for SignalKind<T> {
	fn clone(&self) -> Self {
		*self
	}
}

impl<T> Copy for SignalKind<T> {}

impl<T> fmt::Debug for Signal<T> {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		match self.inner {
			SignalKind::Stored(key) => f
				.debug_tuple("Signal::Stored")
				.field(&crate::owner::arena_node_id(key))
				.finish(),
			SignalKind::Read(read) => f.debug_tuple("Signal::Read").field(&read.id()).finish(),
			SignalKind::Derived(key) => f
				.debug_tuple("Signal::Derived")
				.field(&crate::owner::arena_node_id(key))
				.finish(),
		}
	}
}

impl<T> DefinedAt for Signal<T> {
	fn defined_at(&self) -> Option<&'static Location<'static>> {
		match self.inner {
			SignalKind::Stored(key) | SignalKind::Derived(key) => arena_defined_at(key),
			SignalKind::Read(read) => read.defined_at(),
		}
	}
}

impl<T> Dispose for Signal<T> {
	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn dispose(self) {
		match self.inner {
			SignalKind::Stored(key) | SignalKind::Derived(key) => arena_dispose(key),
			SignalKind::Read(read) => arena_dispose(read.key),
		}
	}

	fn is_disposed(&self) -> bool {
		match self.inner {
			SignalKind::Stored(key) | SignalKind::Derived(key) => !arena_is_alive(key),
			SignalKind::Read(read) => !arena_is_alive(read.key),
		}
	}
}

impl<T: Send + Sync + 'static> Signal<T> {
	/// Creates a constant (non-reactive) [`Signal`] holding `value`.
	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	#[must_use]
	pub fn stored(value: T) -> Self {
		let id = NodeId::next();
		let loc = caller_location();
		let key = arena_insert(id, NodeKind::StoredValue, loc, Arc::new(value));
		Self {
			inner: SignalKind::Stored(key),
		}
	}

	/// Creates a derived [`Signal`] that evaluates `fun` on each read.
	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	#[must_use]
	pub fn derive(fun: impl Fn() -> T + Send + Sync + 'static) -> Self {
		let id = NodeId::next();
		let loc = caller_location();
		let boxed: Arc<Box<DerivedFn<T>>> = Arc::new(Box::new(fun));
		let key = arena_insert(id, NodeKind::Memo, loc, boxed);
		Self {
			inner: SignalKind::Derived(key),
		}
	}
}

impl<T: Send + Sync + 'static> Track for Signal<T> {
	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn track(&self) {
		match self.inner {
			SignalKind::Stored(_) => {}
			SignalKind::Read(read) => read.track(),
			SignalKind::Derived(key) => {
				if let Some(fun) = arena_get::<Box<DerivedFn<T>>>(key) {
					let _ = fun();
				}
			}
		}
	}
}

impl<T: Send + Sync + 'static> WithUntracked for Signal<T> {
	type Value = T;

	fn try_with_untracked<U>(&self, fun: impl FnOnce(&Self::Value) -> U) -> Option<U> {
		match self.inner {
			SignalKind::Stored(key) => arena_get::<T>(key).map(|v| fun(&v)),
			SignalKind::Read(read) => read.try_with_untracked(fun),
			SignalKind::Derived(key) => {
				let eval = arena_get::<Box<DerivedFn<T>>>(key)?;
				let value = graph::untrack(|| eval());
				Some(fun(&value))
			}
		}
	}

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn with_untracked<U>(&self, fun: impl FnOnce(&Self::Value) -> U) -> U {
		match self.inner {
			SignalKind::Stored(key) => {
				let Some(v) = arena_get::<T>(key) else {
					panic_use_after_dispose(
						key,
						NodeKind::StoredValue,
						"with_untracked",
						caller_location(),
					);
				};
				fun(&v)
			}
			SignalKind::Read(read) => read.with_untracked(fun),
			SignalKind::Derived(key) => {
				let Some(eval) = arena_get::<Box<DerivedFn<T>>>(key) else {
					panic_use_after_dispose(
						key,
						NodeKind::Memo,
						"with_untracked",
						caller_location(),
					);
				};
				let value = graph::untrack(|| eval());
				fun(&value)
			}
		}
	}
}

impl<T: Send + Sync + 'static> With for Signal<T> {
	type Value = T;

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn try_with<U>(&self, fun: impl FnOnce(&Self::Value) -> U) -> Option<U> {
		match self.inner {
			SignalKind::Stored(key) => arena_get::<T>(key).map(|v| fun(&v)),
			SignalKind::Read(read) => read.try_with(fun),
			SignalKind::Derived(key) => {
				let eval = arena_get::<Box<DerivedFn<T>>>(key)?;
				let value = eval();
				Some(fun(&value))
			}
		}
	}

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn with<U>(&self, fun: impl FnOnce(&Self::Value) -> U) -> U {
		match self.inner {
			SignalKind::Stored(key) => {
				let Some(v) = arena_get::<T>(key) else {
					panic_use_after_dispose(key, NodeKind::StoredValue, "with", caller_location());
				};
				fun(&v)
			}
			SignalKind::Read(read) => read.with(fun),
			SignalKind::Derived(key) => {
				let Some(eval) = arena_get::<Box<DerivedFn<T>>>(key) else {
					panic_use_after_dispose(key, NodeKind::Memo, "with", caller_location());
				};
				let value = eval();
				fun(&value)
			}
		}
	}
}

impl<T: Clone + Send + Sync + 'static> GetUntracked for Signal<T> {
	type Value = T;

	fn try_get_untracked(&self) -> Option<Self::Value> {
		match self.inner {
			SignalKind::Stored(key) => arena_get::<T>(key).map(|v| (*v).clone()),
			SignalKind::Read(read) => read.try_get_untracked(),
			SignalKind::Derived(key) => {
				let fun = arena_get::<Box<DerivedFn<T>>>(key)?;
				Some(graph::untrack(|| fun()))
			}
		}
	}

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn get_untracked(&self) -> Self::Value {
		match self.inner {
			SignalKind::Stored(key) => {
				let Some(v) = arena_get::<T>(key) else {
					panic_use_after_dispose(
						key,
						NodeKind::StoredValue,
						"get_untracked",
						caller_location(),
					);
				};
				(*v).clone()
			}
			SignalKind::Read(read) => read.get_untracked(),
			SignalKind::Derived(key) => {
				let Some(fun) = arena_get::<Box<DerivedFn<T>>>(key) else {
					panic_use_after_dispose(
						key,
						NodeKind::Memo,
						"get_untracked",
						caller_location(),
					);
				};
				graph::untrack(|| fun())
			}
		}
	}
}

impl<T: Clone + Send + Sync + 'static> Get for Signal<T> {
	type Value = T;

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn try_get(&self) -> Option<Self::Value> {
		match self.inner {
			SignalKind::Stored(key) => arena_get::<T>(key).map(|v| (*v).clone()),
			SignalKind::Read(read) => read.try_get(),
			SignalKind::Derived(key) => {
				let fun = arena_get::<Box<DerivedFn<T>>>(key)?;
				Some(fun())
			}
		}
	}

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn get(&self) -> Self::Value {
		match self.inner {
			SignalKind::Stored(key) => {
				let Some(v) = arena_get::<T>(key) else {
					panic_use_after_dispose(key, NodeKind::StoredValue, "get", caller_location());
				};
				(*v).clone()
			}
			SignalKind::Read(read) => read.get(),
			SignalKind::Derived(key) => {
				let Some(fun) = arena_get::<Box<DerivedFn<T>>>(key) else {
					panic_use_after_dispose(key, NodeKind::Memo, "get", caller_location());
				};
				fun()
			}
		}
	}
}

impl<T: Send + Sync + 'static> From<ReadSignal<T>> for Signal<T> {
	fn from(read: ReadSignal<T>) -> Self {
		Self {
			inner: SignalKind::Read(read),
		}
	}
}

impl<T: Send + Sync + 'static> From<RwSignal<T>> for Signal<T> {
	fn from(rw: RwSignal<T>) -> Self {
		Self {
			inner: SignalKind::Read(rw.read_only()),
		}
	}
}

impl<T: Clone + Send + Sync + 'static> From<ArcReadSignal<T>> for Signal<T> {
	fn from(read: ArcReadSignal<T>) -> Self {
		Self::derive(move || read.get())
	}
}

impl<T: Clone + Send + Sync + 'static> From<ArcRwSignal<T>> for Signal<T> {
	fn from(rw: ArcRwSignal<T>) -> Self {
		Self::derive(move || rw.get())
	}
}

impl<T: Send + Sync + 'static> From<T> for Signal<T> {
	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn from(value: T) -> Self {
		Self::stored(value)
	}
}

impl<T: Send + Sync + 'static> From<T> for Signal<Option<T>> {
	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn from(value: T) -> Self {
		Self::stored(Some(value))
	}
}

impl From<&str> for Signal<String> {
	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn from(value: &str) -> Self {
		Self::stored(value.to_owned())
	}
}

impl From<&str> for Signal<Option<String>> {
	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn from(value: &str) -> Self {
		Self::stored(Some(value.to_owned()))
	}
}
