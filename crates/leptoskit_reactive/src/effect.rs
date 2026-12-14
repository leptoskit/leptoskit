//! Reactive side effects: [`Effect`], [`ImmediateEffect`], and
//! [`RenderEffect`].

use std::marker::PhantomData;
use std::panic::Location;
use std::sync::Arc;
use std::sync::Weak;

use crate::flight_recorder;
use crate::flight_recorder::FlightEventKind;
use crate::graph;
use crate::graph::AnySource;
use crate::graph::AnySubscriber;
use crate::graph::ReactiveNode;
use crate::graph::ScheduledEffect;
use crate::graph::SmallList;
use crate::graph::Subscriber;
use crate::graph::Timer;
use crate::id::NodeId;
use crate::id::NodeKind;
use crate::id::TxId;
use crate::id::caller_location;
use crate::observer;
use crate::owner::ArenaKey;
use crate::owner::Owner;
use crate::owner::arena_dispose;
use crate::owner::arena_insert;
use crate::owner::arena_is_alive;
use crate::sync::Mutex;
use crate::traits::Dispose;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EffectState {
	Clean,
	Check,
	Dirty,
}

type EffectFn<T> = dyn Fn(Option<T>) -> T + Send + Sync;

struct EffectRuntime<T> {
	state: EffectState,
	queued: bool,
	value: Option<T>,
	sources: SmallList<AnySource>,
	child_owner: Option<Owner>,
}

struct EffectInner<T> {
	id: NodeId,
	kind: NodeKind,
	immediate: bool,
	defined_at: Option<&'static Location<'static>>,
	parent_owner: Option<Owner>,
	fun: Box<EffectFn<T>>,
	runtime: Mutex<EffectRuntime<T>>,
	self_sub: AnySubscriber,
	self_weak: Weak<Self>,
}

impl<T: Send + Sync + 'static> EffectInner<T> {
	fn new(
		id: NodeId,
		kind: NodeKind,
		immediate: bool,
		defined_at: Option<&'static Location<'static>>,
		fun: impl Fn(Option<T>) -> T + Send + Sync + 'static,
	) -> Arc<Self> {
		let parent_owner = Owner::current();
		Arc::new_cyclic(|weak: &Weak<Self>| {
			let self_sub = AnySubscriber(
				weak.as_ptr() as usize,
				Weak::clone(weak) as Weak<dyn Subscriber + Send + Sync>,
			);
			Self {
				id,
				kind,
				immediate,
				defined_at,
				parent_owner,
				fun: Box::new(fun),
				runtime: Mutex::new(EffectRuntime {
					state: EffectState::Dirty,
					queued: false,
					value: None,
					sources: SmallList::new(),
					child_owner: None,
				}),
				self_sub,
				self_weak: Weak::clone(weak),
			}
		})
	}

	fn detach_sources(&self) {
		let old_sources = {
			let mut rt = self.runtime.lock();
			if rt.sources.is_empty() {
				return;
			}
			std::mem::take(&mut rt.sources)
		};

		for source in old_sources {
			source.remove_subscriber(&self.self_sub);
		}
	}

	fn execute(&self, tx: TxId) {
		let check_sources = {
			let mut rt = self.runtime.lock();
			match rt.state {
				EffectState::Clean => {
					rt.queued = false;
					return;
				}
				EffectState::Dirty => None,
				EffectState::Check => Some(rt.sources.clone()),
			}
		};

		if let Some(sources) = check_sources {
			let any_changed = sources.into_iter().any(|src| src.update_if_necessary());
			if !any_changed {
				let mut rt = self.runtime.lock();

				if rt.state != EffectState::Dirty {
					rt.state = EffectState::Clean;
					rt.queued = false;
					return;
				}
			}
		}

		let timer = observer::has_observer().then(|| {
			observer::emit_run_started(self.id, tx);
			Timer::start()
		});

		self.detach_sources();

		let (previous_value, existing_owner) = {
			let mut rt = self.runtime.lock();
			rt.state = EffectState::Clean;
			rt.queued = false;
			(rt.value.take(), rt.child_owner.clone())
		};

		let run_owner = if let Some(owner) = existing_owner {
			owner.reset_for_rerun();
			owner
		} else {
			let owner = self
				.parent_owner
				.as_ref()
				.map_or_else(|| Owner::new_root(None), Owner::child);
			self.runtime.lock().child_owner = Some(owner.clone());
			owner
		};

		let next_value =
			run_owner.with(|| self.self_sub.with_observer(|| (self.fun)(previous_value)));

		self.runtime.lock().value = Some(next_value);

		if let Some(timer) = timer {
			observer::emit_run_finished(self.id, tx, true, timer.elapsed_ns());
		}

		flight_recorder::record(
			FlightEventKind::EffectRun,
			tx,
			Some(self.id),
			self.defined_at,
			None,
		);
	}
}

impl<T> Drop for EffectInner<T> {
	fn drop(&mut self) {
		let rt = self.runtime.get_mut();
		let old_sources = std::mem::take(&mut rt.sources);

		for source in old_sources {
			source.remove_subscriber(&self.self_sub);
		}

		if let Some(owner) = rt.child_owner.take() {
			owner.cleanup();
			owner.detach_from_parent();
		}
	}
}

impl<T: Send + Sync + 'static> ReactiveNode for EffectInner<T> {
	fn node_id(&self) -> NodeId {
		self.id
	}

	fn node_kind(&self) -> NodeKind {
		self.kind
	}

	fn node_defined_at(&self) -> Option<&'static Location<'static>> {
		self.defined_at
	}

	fn mark_dirty(&self) {
		let should_queue = {
			let mut rt = self.runtime.lock();
			rt.state = EffectState::Dirty;
			if rt.queued {
				false
			} else {
				rt.queued = true;
				true
			}
		};

		if should_queue {
			graph::schedule_effect(
				Weak::clone(&self.self_weak) as Weak<dyn ScheduledEffect>,
				self.immediate,
			);
		}
	}

	fn mark_check(&self) {
		let should_queue = {
			let mut rt = self.runtime.lock();
			if rt.state == EffectState::Clean {
				rt.state = EffectState::Check;
			}
			if rt.queued {
				false
			} else {
				rt.queued = true;
				true
			}
		};

		if should_queue {
			graph::schedule_effect(
				Weak::clone(&self.self_weak) as Weak<dyn ScheduledEffect>,
				self.immediate,
			);
		}
	}

	fn mark_subscribers_check(&self) {}

	fn update_if_necessary(&self) -> bool {
		false
	}
}

impl<T: Send + Sync + 'static> Subscriber for EffectInner<T> {
	fn add_source(&self, source: AnySource) {
		let mut rt = self.runtime.lock();

		if !rt.sources.any(|existing| existing == &source) {
			rt.sources.push(source);
		}
	}

	fn clear_sources(&self, _subscriber: &AnySubscriber) {
		self.detach_sources();
	}
}

impl<T: Send + Sync + 'static> ScheduledEffect for EffectInner<T> {
	fn node_id(&self) -> NodeId {
		self.id
	}

	fn node_kind(&self) -> NodeKind {
		self.kind
	}

	fn defined_at(&self) -> Option<&'static Location<'static>> {
		self.defined_at
	}

	fn run_scheduled(&self, tx: TxId) {
		self.execute(tx);
	}
}

/// Arena-owned reactive side effect that re-runs whenever any signal it reads
/// changes.
pub struct Effect<T: 'static = ()> {
	key: ArenaKey,
	_marker: PhantomData<fn() -> T>,
}

impl<T: 'static> Clone for Effect<T> {
	fn clone(&self) -> Self {
		*self
	}
}

impl<T: 'static> Copy for Effect<T> {}

impl<T: Send + Sync + 'static> Effect<T> {
	/// Creates a new reactive effect that runs on client/native targets and
	/// re-runs whenever its tracked dependencies change.
	///
	/// Unlike [`Effect::new_isomorphic`], client effects never run during SSR
	/// (`!shared_context.is_browser()`) and defer their initial run past the
	/// first hydration pass (`shared_context.is_hydrating()`) so server HTML
	/// and the browser's first render agree.
	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	pub fn new(fun: impl Fn(Option<T>) -> T + Send + Sync + 'static) -> Self {
		let loc = caller_location();
		if let Some(shared) = Owner::current_shared_context() {
			if !shared.is_browser() {
				return Self::create_inert(NodeKind::Effect, loc, fun);
			}

			if shared.is_hydrating() {
				return Self::create_deferred(NodeKind::Effect, false, loc, fun);
			}
		}

		Self::create(NodeKind::Effect, false, loc, fun)
	}

	/// Creates an isomorphic effect that also runs during SSR.
	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	pub fn new_isomorphic(fun: impl Fn(Option<T>) -> T + Send + Sync + 'static) -> Self {
		Self::create(NodeKind::Effect, false, caller_location(), fun)
	}

	fn create(
		kind: NodeKind,
		immediate: bool,
		loc: Option<&'static Location<'static>>,
		fun: impl Fn(Option<T>) -> T + Send + Sync + 'static,
	) -> Self {
		let id = NodeId::next();
		let inner = EffectInner::new(id, kind, immediate, loc, fun);
		let key = arena_insert(id, kind, loc, Arc::clone(&inner));
		inner.execute(graph::current_tx());
		Self {
			key,
			_marker: PhantomData,
		}
	}

	fn create_inert(
		kind: NodeKind,
		loc: Option<&'static Location<'static>>,
		fun: impl Fn(Option<T>) -> T + Send + Sync + 'static,
	) -> Self {
		let id = NodeId::next();
		let inner = EffectInner::new(id, kind, false, loc, fun);
		let key = arena_insert(id, kind, loc, inner);
		Self {
			key,
			_marker: PhantomData,
		}
	}

	fn create_deferred(
		kind: NodeKind,
		immediate: bool,
		loc: Option<&'static Location<'static>>,
		fun: impl Fn(Option<T>) -> T + Send + Sync + 'static,
	) -> Self {
		let id = NodeId::next();
		let inner = EffectInner::new(id, kind, immediate, loc, fun);
		let key = arena_insert(id, kind, loc, Arc::clone(&inner));
		let weak = Arc::downgrade(&inner);
		crate::executor::Executor::spawn_local(async move {
			if let Some(inner) = weak.upgrade() {
				inner.execute(graph::current_tx());
			}
		});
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

impl<T: 'static> Dispose for Effect<T> {
	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn dispose(self) {
		arena_dispose(self.key);
	}

	fn is_disposed(&self) -> bool {
		!arena_is_alive(self.key)
	}
}

/// Synchronous reactive effect that runs immediately on notification (or first
/// when a [`crate::batch`] completes).
#[derive(Clone, Copy)]
pub struct ImmediateEffect {
	key: ArenaKey,
}

impl ImmediateEffect {
	/// Creates a synchronous immediate effect owned by the current [`Owner`].
	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	pub fn new(fun: impl Fn() + Send + Sync + 'static) -> Self {
		let id = NodeId::next();
		let loc = caller_location();
		let inner = EffectInner::new(
			id,
			NodeKind::ImmediateEffect,
			true,
			loc,
			move |_: Option<()>| {
				fun();
			},
		);
		let key = arena_insert(id, NodeKind::ImmediateEffect, loc, Arc::clone(&inner));
		inner.execute(graph::current_tx());
		Self { key }
	}

	/// Creates a synchronous immediate effect owned by the current [`Owner`].
	///
	/// Alias for [`Self::new`]; `leptoskit_reactive` runs immediate effects
	/// consistently on both server and client targets.
	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	pub fn new_isomorphic(fun: impl Fn() + Send + Sync + 'static) -> Self {
		Self::new(fun)
	}

	/// Stable node id.
	#[must_use]
	pub fn id(self) -> NodeId {
		crate::owner::arena_node_id(self.key)
	}
}

impl Dispose for ImmediateEffect {
	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn dispose(self) {
		arena_dispose(self.key);
	}

	fn is_disposed(&self) -> bool {
		!arena_is_alive(self.key)
	}
}

/// Synchronous render effect used by web/native renderers to bind a DOM node
/// or widget property directly to signals.
pub struct RenderEffect<T: 'static = ()> {
	key: ArenaKey,
	_marker: PhantomData<fn() -> T>,
}

impl<T: 'static> Clone for RenderEffect<T> {
	fn clone(&self) -> Self {
		*self
	}
}

impl<T: 'static> Copy for RenderEffect<T> {}

impl<T: Send + Sync + 'static> RenderEffect<T> {
	/// Creates a render effect that runs immediately with `None` and re-runs
	/// with its previous return value whenever tracked signals change.
	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	pub fn new(fun: impl Fn(Option<T>) -> T + Send + Sync + 'static) -> Self {
		let id = NodeId::next();
		let loc = caller_location();
		let inner = EffectInner::new(id, NodeKind::RenderEffect, true, loc, fun);
		let key = arena_insert(id, NodeKind::RenderEffect, loc, Arc::clone(&inner));
		inner.execute(graph::current_tx());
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

impl<T: 'static> Dispose for RenderEffect<T> {
	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn dispose(self) {
		arena_dispose(self.key);
	}

	fn is_disposed(&self) -> bool {
		!arena_is_alive(self.key)
	}
}
