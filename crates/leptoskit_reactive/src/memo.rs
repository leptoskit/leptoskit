//! Glitch-free lazy push-pull memos (`ArcMemo` and arena-owned `Memo`).

use std::fmt;
use std::marker::PhantomData;
use std::panic::Location;
use std::sync::Arc;
use std::sync::Weak;
use std::sync::atomic::AtomicU8;
use std::sync::atomic::Ordering;

use crate::edges::EdgeList;
use crate::flight_recorder;
use crate::flight_recorder::FlightEventKind;
use crate::graph;
use crate::graph::AnySource;
use crate::graph::AnySubscriber;
use crate::graph::ReactiveNode;
use crate::graph::SmallList;
use crate::graph::Source;
use crate::graph::Subscriber;
use crate::graph::SubscriberSet;
use crate::graph::Timer;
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
use crate::signal::Signal;
use crate::sync::Mutex;
use crate::sync::RwLock;
use crate::traits::DefinedAt;
use crate::traits::Dispose;
use crate::traits::Get;
use crate::traits::GetUntracked;
use crate::traits::Track;
use crate::traits::With;
use crate::traits::WithUntracked;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
enum MemoState {
	Clean = 0,
	Check = 1,
	Dirty = 2,
}

type ComputeFn<T> = dyn Fn(Option<&T>) -> T + Send + Sync;

struct MemoMeta {
	state: MemoState,
	sources: EdgeList<AnySource>,
	/// Sources kept from the previous run while recomputing so steady-state
	/// dependencies skip both `remove_subscriber` and `add_subscriber`.
	prev_sources: EdgeList<AnySource>,
	subscribers: SubscriberSet,
}

/// Non-generic dependency and state bookkeeping shared across all `MemoInner<T>`
/// monomorphizations so graph maintenance compiles once regardless of how many
/// distinct memo value types an app creates.
struct MemoGraph {
	id: NodeId,
	defined_at: Option<&'static Location<'static>>,
	state_atomic: AtomicU8,
	meta: Mutex<MemoMeta>,
	self_sub: AnySubscriber,
}

impl MemoGraph {
	fn new(
		id: NodeId,
		defined_at: Option<&'static Location<'static>>,
		self_sub: AnySubscriber,
	) -> Self {
		Self {
			id,
			defined_at,
			state_atomic: AtomicU8::new(MemoState::Dirty as u8),
			meta: Mutex::new(MemoMeta {
				state: MemoState::Dirty,
				sources: EdgeList::default(),
				prev_sources: EdgeList::default(),
				subscribers: SubscriberSet::default(),
			}),
			self_sub,
		}
	}

	#[inline]
	fn set_state(&self, meta: &mut MemoMeta, state: MemoState) {
		meta.state = state;
		self.state_atomic.store(state as u8, Ordering::Release);
	}

	fn detach_sources(&self) {
		let (old_sources, prev_sources) = {
			let mut meta = self.meta.lock();
			if meta.sources.is_empty() && meta.prev_sources.is_empty() {
				return;
			}

			(meta.sources.take(), meta.prev_sources.take())
		};

		for source in old_sources {
			source.remove_subscriber(&self.self_sub);
		}

		for source in prev_sources {
			source.remove_subscriber(&self.self_sub);
		}
	}

	fn begin_recompute(&self) -> (graph::EvalGuard, crate::id::TxId, Option<Timer>) {
		let eval_guard = graph::enter_eval(self.id, NodeKind::Memo, self.defined_at);
		let tx = graph::current_tx();
		let timer = observer::has_observer().then(|| {
			observer::emit_run_started(self.id, tx);
			Timer::start()
		});

		{
			let mut guard = self.meta.lock();
			let meta = &mut *guard;
			std::mem::swap(&mut meta.prev_sources, &mut meta.sources);
			meta.sources.clear();
		}

		(eval_guard, tx, timer)
	}

	fn finish_recompute(&self, tx: crate::id::TxId, timer: Option<Timer>, changed: bool) {
		let (subs, stale_sources) = {
			let mut meta = self.meta.lock();
			self.set_state(&mut meta, MemoState::Clean);
			let mut stale = SmallList::new();
			meta.prev_sources.for_each(|old| {
				if !meta.sources.contains(old) {
					stale.push(old.clone());
				}
			});
			meta.prev_sources.clear();
			let subs = if changed {
				meta.subscribers.snapshot_live()
			} else {
				SmallList::new()
			};

			(subs, stale)
		};

		for stale in stale_sources {
			stale.remove_subscriber(&self.self_sub);
		}

		if !subs.is_empty() {
			let _batch = graph::BatchGuard::enter();

			for sub in subs {
				sub.mark_dirty_from_memo();
			}
		}

		if let Some(timer) = timer {
			observer::emit_run_finished(self.id, tx, changed, timer.elapsed_ns());
		}

		flight_recorder::record(
			FlightEventKind::MemoRun,
			tx,
			Some(self.id),
			self.defined_at,
			None,
		);
	}

	fn mark_dirty(&self) {
		let subs = {
			let mut meta = self.meta.lock();
			if meta.state == MemoState::Dirty {
				return;
			}

			self.set_state(&mut meta, MemoState::Dirty);
			meta.subscribers.snapshot_live()
		};

		if !subs.is_empty() {
			let _batch = graph::BatchGuard::enter();

			for sub in subs {
				sub.mark_check();
			}
		}
	}

	fn mark_check(&self) {
		let subs = {
			let mut meta = self.meta.lock();
			if meta.state != MemoState::Clean {
				return;
			}

			self.set_state(&mut meta, MemoState::Check);
			meta.subscribers.snapshot_live()
		};

		if !subs.is_empty() {
			let _batch = graph::BatchGuard::enter();

			for sub in subs {
				sub.mark_check();
			}
		}
	}

	fn mark_subscribers_check(&self) {
		let subs = self.meta.lock().subscribers.snapshot_live();

		if !subs.is_empty() {
			let _batch = graph::BatchGuard::enter();

			for sub in subs {
				sub.mark_check();
			}
		}
	}

	fn needs_recompute(&self) -> bool {
		if self.state_atomic.load(Ordering::Acquire) == MemoState::Clean as u8 {
			return false;
		}

		let sources = {
			let meta = self.meta.lock();
			match meta.state {
				MemoState::Clean => return false,
				MemoState::Dirty => return true,
				MemoState::Check => meta.sources.snapshot(),
			}
		};

		let mut any_changed = false;

		for source in sources {
			if source.update_if_necessary() {
				any_changed = true;
				break;
			}
		}

		if any_changed {
			true
		} else {
			let mut meta = self.meta.lock();

			if meta.state == MemoState::Dirty {
				true
			} else {
				self.set_state(&mut meta, MemoState::Clean);

				false
			}
		}
	}

	fn add_subscriber(&self, subscriber: AnySubscriber) {
		self.meta.lock().subscribers.add(subscriber);
	}

	fn remove_subscriber(&self, subscriber: &AnySubscriber) {
		self.meta.lock().subscribers.remove(self.id, subscriber);
	}

	fn clear_subscribers(&self) {
		self.meta.lock().subscribers.clear(self.id);
	}

	fn add_source(&self, source: AnySource) {
		self.meta.lock().sources.insert(source);
	}

	fn track_source_edge(&self, source: AnySource) -> bool {
		let mut meta = self.meta.lock();

		let already_subscribed = meta.prev_sources.contains(&source);
		meta.sources.insert(source) && !already_subscribed
	}
}

pub(crate) struct MemoInner<T> {
	graph: MemoGraph,
	value: RwLock<Option<T>>,
	compute: Box<ComputeFn<T>>,
}

impl<T: PartialEq + Send + Sync + 'static> MemoInner<T> {
	fn new(
		id: NodeId,
		defined_at: Option<&'static Location<'static>>,
		compute: impl Fn(Option<&T>) -> T + Send + Sync + 'static,
	) -> Arc<Self> {
		Arc::new_cyclic(|weak: &Weak<Self>| {
			let self_sub = AnySubscriber(
				weak.as_ptr() as usize,
				Weak::clone(weak) as Weak<dyn Subscriber + Send + Sync>,
			);
			Self {
				graph: MemoGraph::new(id, defined_at, self_sub),
				value: RwLock::new(None),
				compute: Box::new(compute),
			}
		})
	}

	fn recompute(&self) -> bool {
		let (eval_guard, tx, timer) = self.graph.begin_recompute();

		let next = self.graph.self_sub.with_observer(|| {
			let prev = self.value.read_recursive();
			(self.compute)(prev.as_ref())
		});
		drop(eval_guard);

		let changed = {
			let mut slot = self.value.write();
			let changed = slot.as_ref() != Some(&next);
			if changed {
				*slot = Some(next);
			}

			changed
		};

		self.graph.finish_recompute(tx, timer, changed);
		changed
	}
}

impl<T: PartialEq + Send + Sync + 'static> ReactiveNode for MemoInner<T> {
	fn node_id(&self) -> NodeId {
		self.graph.id
	}

	fn node_kind(&self) -> NodeKind {
		NodeKind::Memo
	}

	fn node_defined_at(&self) -> Option<&'static Location<'static>> {
		self.graph.defined_at
	}

	fn mark_dirty(&self) {
		self.graph.mark_dirty();
	}

	fn mark_check(&self) {
		self.graph.mark_check();
	}

	fn mark_subscribers_check(&self) {
		self.graph.mark_subscribers_check();
	}

	fn update_if_necessary(&self) -> bool {
		if self.graph.needs_recompute() {
			self.recompute()
		} else {
			false
		}
	}
}

impl<T: PartialEq + Send + Sync + 'static> Source for MemoInner<T> {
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

impl<T: PartialEq + Send + Sync + 'static> Subscriber for MemoInner<T> {
	fn add_source(&self, source: AnySource) {
		self.graph.add_source(source);
	}

	fn track_source_edge(&self, source: AnySource) -> bool {
		self.graph.track_source_edge(source)
	}

	fn clear_sources(&self, _subscriber: &AnySubscriber) {
		self.graph.detach_sources();
	}
}

/// Reference-counted cached derived computation.
///
/// Recomputes lazily when read after an upstream signal changes, and suppresses
/// downstream notifications whenever the new value equals the previous value.
pub struct ArcMemo<T> {
	inner: Arc<MemoInner<T>>,
}

impl<T> Clone for ArcMemo<T> {
	fn clone(&self) -> Self {
		Self {
			inner: Arc::clone(&self.inner),
		}
	}
}

impl<T: PartialEq + Send + Sync + 'static> ArcMemo<T> {
	/// Creates a new reference-counted memo computing its value from `fun`.
	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	#[must_use]
	pub fn new(fun: impl Fn(Option<&T>) -> T + Send + Sync + 'static) -> Self {
		let id = NodeId::next();
		let loc = caller_location();
		observer::emit_created(id, NodeKind::Memo, loc, None);
		let inner = MemoInner::new(id, loc, fun);
		// Eagerly compute once so initial subscriptions are live.
		inner.update_if_necessary();
		Self { inner }
	}

	/// Stable node id.
	#[must_use]
	pub fn id(&self) -> NodeId {
		self.inner.graph.id
	}
}

impl<T: fmt::Debug + PartialEq + Send + Sync + 'static> fmt::Debug for ArcMemo<T> {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.debug_struct("ArcMemo")
			.field("id", &self.inner.graph.id)
			.finish()
	}
}

impl<T: PartialEq + Send + Sync + 'static> DefinedAt for ArcMemo<T> {
	fn defined_at(&self) -> Option<&'static Location<'static>> {
		self.inner.graph.defined_at
	}
}

impl<T: PartialEq + Send + Sync + 'static> ToAnySource for ArcMemo<T> {
	fn to_any_source(&self) -> AnySource {
		arc_as_any_source(&self.inner)
	}
}

impl<T: PartialEq + Send + Sync + 'static> Track for ArcMemo<T> {
	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn track(&self) {
		graph::track_source(self.inner.as_ref(), &|| arc_as_any_source(&self.inner));
	}
}

impl<T: PartialEq + Send + Sync + 'static> WithUntracked for ArcMemo<T> {
	type Value = T;

	fn try_with_untracked<U>(&self, fun: impl FnOnce(&Self::Value) -> U) -> Option<U> {
		self.inner.update_if_necessary();
		let guard = self.inner.value.read_recursive();
		guard.as_ref().map(fun)
	}

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn with_untracked<U>(&self, fun: impl FnOnce(&Self::Value) -> U) -> U {
		self.inner.update_if_necessary();
		let guard = self.inner.value.read_recursive();
		fun(guard.as_ref().expect("memo value initialized"))
	}
}

impl<T: PartialEq + Send + Sync + 'static> With for ArcMemo<T> {
	type Value = T;

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn try_with<U>(&self, fun: impl FnOnce(&Self::Value) -> U) -> Option<U> {
		self.track();
		self.try_with_untracked(fun)
	}

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn with<U>(&self, fun: impl FnOnce(&Self::Value) -> U) -> U {
		self.track();
		self.with_untracked(fun)
	}
}

impl<T: Clone + PartialEq + Send + Sync + 'static> GetUntracked for ArcMemo<T> {
	type Value = T;

	fn try_get_untracked(&self) -> Option<Self::Value> {
		self.try_with_untracked(Clone::clone)
	}

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn get_untracked(&self) -> Self::Value {
		self.with_untracked(Clone::clone)
	}
}

impl<T: Clone + PartialEq + Send + Sync + 'static> Get for ArcMemo<T> {
	type Value = T;

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn try_get(&self) -> Option<Self::Value> {
		self.try_with(Clone::clone)
	}

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn get(&self) -> Self::Value {
		self.with(Clone::clone)
	}
}

/// Arena-owned `Copy` memo tied to the current [`crate::Owner`].
pub struct Memo<T> {
	key: ArenaKey,
	_marker: PhantomData<fn() -> T>,
}

impl<T> Clone for Memo<T> {
	fn clone(&self) -> Self {
		*self
	}
}

impl<T> Copy for Memo<T> {}

impl<T> PartialEq for Memo<T> {
	fn eq(&self, other: &Self) -> bool {
		self.key == other.key
	}
}

impl<T> Eq for Memo<T> {}

impl<T> std::hash::Hash for Memo<T> {
	fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
		self.key.hash(state);
	}
}

impl<T: PartialEq + Send + Sync + 'static> Memo<T> {
	/// Creates a new arena-owned memo attached to the current [`crate::Owner`].
	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	#[must_use]
	pub fn new(fun: impl Fn(Option<&T>) -> T + Send + Sync + 'static) -> Self {
		let id = NodeId::next();
		let loc = caller_location();
		let inner = MemoInner::new(id, loc, fun);
		let key = arena_insert(id, NodeKind::Memo, loc, Arc::clone(&inner));
		inner.update_if_necessary();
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
}

impl<T> fmt::Debug for Memo<T> {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.debug_tuple("Memo")
			.field(&crate::owner::arena_node_id(self.key))
			.finish()
	}
}

impl<T> DefinedAt for Memo<T> {
	fn defined_at(&self) -> Option<&'static Location<'static>> {
		arena_defined_at(self.key)
	}
}

impl<T: PartialEq + Send + Sync + 'static> Track for Memo<T> {
	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn track(&self) {
		if let Some(inner) = arena_get::<MemoInner<T>>(self.key) {
			graph::track_source(inner.as_ref(), &|| arc_as_any_source(&inner));
		}
	}
}

impl<T: PartialEq + Send + Sync + 'static> WithUntracked for Memo<T> {
	type Value = T;

	fn try_with_untracked<U>(&self, fun: impl FnOnce(&Self::Value) -> U) -> Option<U> {
		let inner = arena_get::<MemoInner<T>>(self.key)?;
		inner.update_if_necessary();
		let guard = inner.value.read_recursive();
		guard.as_ref().map(fun)
	}

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn with_untracked<U>(&self, fun: impl FnOnce(&Self::Value) -> U) -> U {
		let Some(inner) = arena_get::<MemoInner<T>>(self.key) else {
			panic_use_after_dispose(
				self.key,
				NodeKind::Memo,
				"with_untracked",
				caller_location(),
			);
		};
		inner.update_if_necessary();
		let guard = inner.value.read_recursive();
		fun(guard.as_ref().expect("memo value initialized"))
	}
}

impl<T: PartialEq + Send + Sync + 'static> With for Memo<T> {
	type Value = T;

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn try_with<U>(&self, fun: impl FnOnce(&Self::Value) -> U) -> Option<U> {
		let inner = arena_get::<MemoInner<T>>(self.key)?;
		graph::track_source(inner.as_ref(), &|| arc_as_any_source(&inner));
		inner.update_if_necessary();
		let guard = inner.value.read_recursive();
		guard.as_ref().map(fun)
	}

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn with<U>(&self, fun: impl FnOnce(&Self::Value) -> U) -> U {
		let Some(inner) = arena_get::<MemoInner<T>>(self.key) else {
			panic_use_after_dispose(self.key, NodeKind::Memo, "with", caller_location());
		};
		graph::track_source(inner.as_ref(), &|| arc_as_any_source(&inner));
		inner.update_if_necessary();
		let guard = inner.value.read_recursive();
		fun(guard.as_ref().expect("memo value initialized"))
	}
}

impl<T: Clone + PartialEq + Send + Sync + 'static> GetUntracked for Memo<T> {
	type Value = T;

	fn try_get_untracked(&self) -> Option<Self::Value> {
		self.try_with_untracked(Clone::clone)
	}

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn get_untracked(&self) -> Self::Value {
		self.with_untracked(Clone::clone)
	}
}

impl<T: Clone + PartialEq + Send + Sync + 'static> Get for Memo<T> {
	type Value = T;

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn try_get(&self) -> Option<Self::Value> {
		self.try_with(Clone::clone)
	}

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn get(&self) -> Self::Value {
		self.with(Clone::clone)
	}
}

impl<T> Dispose for Memo<T> {
	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn dispose(self) {
		arena_dispose(self.key);
	}

	fn is_disposed(&self) -> bool {
		!arena_is_alive(self.key)
	}
}

impl<T: Clone + PartialEq + Send + Sync + 'static> From<Memo<T>> for Signal<T> {
	fn from(memo: Memo<T>) -> Self {
		Self::derive(move || memo.get())
	}
}

impl<T: Clone + PartialEq + Send + Sync + 'static> From<ArcMemo<T>> for Signal<T> {
	fn from(memo: ArcMemo<T>) -> Self {
		Self::derive(move || memo.get())
	}
}
