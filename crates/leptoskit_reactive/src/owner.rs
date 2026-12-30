//! Hierarchical reactive ownership, generational arena storage, context,
//! cleanup hooks, disposal tombstones, and SSR shared hydration context.

use std::any::Any;
use std::any::TypeId;
use std::cell::RefCell;
use std::collections::HashMap;
#[cfg(any(test, feature = "diagnostics"))]
use std::collections::VecDeque;
use std::panic::Location;
use std::sync::Arc;
use std::sync::Weak;

use crate::flight_recorder;
use crate::flight_recorder::FlightEventKind;
use crate::graph;
use crate::id::NodeId;
use crate::id::NodeKind;
use crate::id::OwnerId;
use crate::id::SourceSite;
use crate::id::caller_location;
use crate::observer;
use crate::observer::DisposalRecord;
use crate::observer::UseAfterDisposeReport;
use crate::sync::Mutex;
use crate::sync::RwLock;

/// Number of recent disposal tombstones retained for use-after-dispose
/// forensics.
#[cfg(any(test, feature = "diagnostics"))]
const MAX_TOMBSTONES: usize = 512;

/// Generational arena key for `Copy` reactive handles (`RwSignal`, `Memo`,
/// `StoredValue`, etc.). Kept to 8 bytes (`slot` + `generation`) so `Copy`
/// reactive handles fit in a single machine word.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct ArenaKey {
	pub(crate) slot: u32,
	pub(crate) generation: u32,
}

struct ArenaEntry {
	generation: u32,
	node: NodeId,
	kind: NodeKind,
	defined_at: Option<&'static Location<'static>>,
	owner: Option<OwnerId>,
	owner_defined_at: Option<&'static Location<'static>>,
	value: Option<Arc<dyn Any + Send + Sync>>,
}

struct Arena {
	entries: Vec<ArenaEntry>,
	free: Vec<u32>,
	#[cfg(any(test, feature = "diagnostics"))]
	tombstones: VecDeque<(ArenaKey, DisposalRecord)>,
}

impl Arena {
	const fn new() -> Self {
		Self {
			entries: Vec::new(),
			free: Vec::new(),
			#[cfg(any(test, feature = "diagnostics"))]
			tombstones: VecDeque::new(),
		}
	}

	fn insert(
		&mut self,
		node: NodeId,
		kind: NodeKind,
		defined_at: Option<&'static Location<'static>>,
		owner: Option<(OwnerId, Option<&'static Location<'static>>)>,
		value: Arc<dyn Any + Send + Sync>,
	) -> ArenaKey {
		let (owner_id, owner_defined_at) = match owner {
			Some((id, loc)) => (Some(id), loc),
			None => (None, None),
		};

		if let Some(slot) = self.free.pop() {
			let entry = &mut self.entries[slot as usize];
			entry.generation = entry.generation.wrapping_add(1).max(1);
			entry.node = node;
			entry.kind = kind;
			entry.defined_at = defined_at;
			entry.owner = owner_id;
			entry.owner_defined_at = owner_defined_at;
			entry.value = Some(value);

			return ArenaKey {
				slot,
				generation: entry.generation,
			};
		}

		let slot = u32::try_from(self.entries.len()).expect("reactive arena slot capacity");
		self.entries.push(ArenaEntry {
			generation: 1,
			node,
			kind,
			defined_at,
			owner: owner_id,
			owner_defined_at,
			value: Some(value),
		});
		ArenaKey {
			slot,
			generation: 1,
		}
	}

	fn get(&self, key: ArenaKey) -> Option<Arc<dyn Any + Send + Sync>> {
		let entry = self.entries.get(key.slot as usize)?;

		if entry.generation == key.generation {
			entry.value.clone()
		} else {
			None
		}
	}

	fn is_alive(&self, key: ArenaKey) -> bool {
		self.entries
			.get(key.slot as usize)
			.is_some_and(|entry| entry.generation == key.generation && entry.value.is_some())
	}

	fn defined_at(&self, key: ArenaKey) -> Option<&'static Location<'static>> {
		let entry = self.entries.get(key.slot as usize)?;
		(entry.generation == key.generation).then_some(entry.defined_at)?
	}

	fn node_id(&self, key: ArenaKey) -> NodeId {
		if let Some(entry) = self.entries.get(key.slot as usize)
			&& entry.generation == key.generation
		{
			return entry.node;
		}
		self.find_tombstone_by_key(key)
			.map_or(NodeId(0), |rec| rec.node)
	}

	fn remove(
		&mut self,
		key: ArenaKey,
		disposed_at: Option<&'static Location<'static>>,
	) -> Option<(Arc<dyn Any + Send + Sync>, Option<DisposalRecord>)> {
		let entry = self.entries.get_mut(key.slot as usize)?;

		if entry.generation != key.generation {
			return None;
		}

		let value = entry.value.take()?;
		let record = if cfg!(any(test, feature = "diagnostics")) || observer::has_observer() {
			let rec = DisposalRecord {
				node: entry.node,
				kind: entry.kind,
				created_at: entry.defined_at.map(SourceSite::from_location),
				owner: entry.owner,
				owner_defined_at: entry.owner_defined_at.map(SourceSite::from_location),
				disposed_tx: graph::current_tx(),
				disposed_at: disposed_at.map(SourceSite::from_location),
			};
			#[cfg(any(test, feature = "diagnostics"))]
			{
				if self.tombstones.len() >= MAX_TOMBSTONES {
					self.tombstones.pop_front();
				}

				self.tombstones.push_back((key, rec.clone()));
			}
			Some(rec)
		} else {
			None
		};

		entry.generation = entry.generation.wrapping_add(1).max(1);
		self.free.push(key.slot);
		Some((value, record))
	}

	#[cfg(any(test, feature = "diagnostics"))]
	fn find_tombstone(&self, node: NodeId) -> Option<DisposalRecord> {
		self.tombstones
			.iter()
			.rev()
			.find(|(_, rec)| rec.node == node)
			.map(|(_, rec)| rec.clone())
	}

	#[cfg(not(any(test, feature = "diagnostics")))]
	#[allow(clippy::unused_self)]
	const fn find_tombstone(&self, _node: NodeId) -> Option<DisposalRecord> {
		None
	}

	#[cfg(any(test, feature = "diagnostics"))]
	fn find_tombstone_by_key(&self, key: ArenaKey) -> Option<DisposalRecord> {
		self.tombstones
			.iter()
			.rev()
			.find(|(k, _)| *k == key)
			.map(|(_, rec)| rec.clone())
	}

	#[cfg(not(any(test, feature = "diagnostics")))]
	#[allow(clippy::unused_self)]
	const fn find_tombstone_by_key(&self, _key: ArenaKey) -> Option<DisposalRecord> {
		None
	}
}

static ARENA: RwLock<Arena> = RwLock::new(Arena::new());

/// Inserts a value into the global generational arena and attaches it to the
/// current [`Owner`] (if one is set on this thread).
pub(crate) fn arena_insert<T: Send + Sync + 'static>(
	node: NodeId,
	kind: NodeKind,
	defined_at: Option<&'static Location<'static>>,
	value: Arc<T>,
) -> ArenaKey {
	insert_any(node, kind, defined_at, value)
}

/// [`arena_insert`] for any value: one copy serves every node type.
fn insert_any(
	node: NodeId,
	kind: NodeKind,
	defined_at: Option<&'static Location<'static>>,
	value: Arc<dyn Any + Send + Sync>,
) -> ArenaKey {
	let owner = Owner::current();
	let owner_meta = owner.as_ref().map(|o| (o.id(), o.defined_at()));
	let key = ARENA
		.write()
		.insert(node, kind, defined_at, owner_meta, value);

	if let Some(owner) = &owner {
		owner.register_key(key);
	}

	observer::emit_created(node, kind, defined_at, owner.map(|o| o.id()));
	key
}

/// Fetches a live `Arc<T>` from the arena by key.
pub(crate) fn arena_get<T: Send + Sync + 'static>(key: ArenaKey) -> Option<Arc<T>> {
	ARENA
		.read()
		.get(key)
		.and_then(|any| any.downcast::<T>().ok())
}

/// Whether `key` is still live in the arena.
pub(crate) fn arena_is_alive(key: ArenaKey) -> bool {
	ARENA.read().is_alive(key)
}

/// Source location where `key` was defined, if live.
pub(crate) fn arena_defined_at(key: ArenaKey) -> Option<&'static Location<'static>> {
	ARENA.read().defined_at(key)
}

/// Stable [`NodeId`] for `key`, looking up either the live entry or a recent
/// disposal tombstone.
pub(crate) fn arena_node_id(key: ArenaKey) -> NodeId {
	ARENA.read().node_id(key)
}

/// Disposes `key` from the arena, drops its stored value outside the arena
/// lock, records a disposal tombstone, and notifies observers + flight
/// recorder.
#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
pub(crate) fn arena_dispose(key: ArenaKey) {
	arena_dispose_at(key, caller_location());
}

pub(crate) fn arena_dispose_at(key: ArenaKey, disposed_at: Option<&'static Location<'static>>) {
	let removed = ARENA.write().remove(key, disposed_at);

	if let Some((value, record)) = removed {
		// Drop value outside the arena lock to prevent reentrancy deadlocks.
		drop(value);

		if let Some(record) = record {
			observer::emit_disposed(&record);
			flight_recorder::record(
				FlightEventKind::Disposed,
				record.disposed_tx,
				Some(record.node),
				disposed_at,
				None,
			);
		}
	}
}

/// Disposes every key in `keys` in LIFO order while acquiring `ARENA.write()`
/// once, then drops all removed values and emits disposal records after the
/// arena write lock is released so user `Drop` impls never deadlock on arena
/// re-entrancy.
pub(crate) fn arena_dispose_batch(
	keys: &[ArenaKey],
	disposed_at: Option<&'static Location<'static>>,
) {
	match keys {
		[] => return,
		[single] => {
			arena_dispose_at(*single, disposed_at);
			return;
		}
		_ => {}
	}

	let mut values: Vec<Arc<dyn Any + Send + Sync>> = Vec::with_capacity(keys.len());
	let mut records: Vec<DisposalRecord> = Vec::new();
	let mut arena = ARENA.write();

	for &key in keys.iter().rev() {
		if let Some((value, record)) = arena.remove(key, disposed_at) {
			values.push(value);

			if let Some(record) = record {
				records.push(record);
			}
		}
	}

	// Drop all removed values outside `ARENA.write()` so user `Drop` impls
	// (including nested `Owner::cleanup` calls) can safely re-enter the arena.
	drop(arena);
	drop(values);

	for record in records {
		observer::emit_disposed(&record);
		flight_recorder::record(
			FlightEventKind::Disposed,
			record.disposed_tx,
			Some(record.node),
			disposed_at,
			None,
		);
	}
}

/// Looks up the disposal tombstone for a disposed node id, if still retained.
#[must_use]
pub fn disposal_record(node: NodeId) -> Option<DisposalRecord> {
	ARENA.read().find_tombstone(node)
}

/// Builds a causal [`UseAfterDisposeReport`], notifies observers and flight
/// recorder, and panics with an agent- and human-readable forensic trace.
#[cold]
pub(crate) fn panic_use_after_dispose(
	key: ArenaKey,
	kind: NodeKind,
	operation: &str,
	access_at: Option<&'static Location<'static>>,
) -> ! {
	let disposal = ARENA.read().find_tombstone_by_key(key);
	let node = disposal.as_ref().map_or(NodeId(0), |rec| rec.node);
	let report = UseAfterDisposeReport {
		node,
		kind,
		operation: operation.to_owned(),
		access_at: access_at.map_or_else(SourceSite::unknown, SourceSite::from_location),
		active_subscriber: graph::current_observer_id(),
		disposal,
	};
	observer::emit_use_after_dispose(&report);
	flight_recorder::record(
		FlightEventKind::UseAfterDispose,
		graph::current_tx(),
		Some(node),
		access_at,
		None,
	);
	panic!("{report}");
}

/// SSR / hydration shared context attached to a root [`Owner`].
///
/// Replaces external `hydration_context` with a minimal, owned contract for
/// serializing server-resolved data (such as `leptoskit_query` caches or
/// `SharedValue`s) into HTML and replaying them during client hydration.
pub trait SharedContext: Send + Sync + 'static {
	/// Whether code is currently running in a browser hydration/CSR context.
	fn is_browser(&self) -> bool;

	/// Allocates the next deterministic hydration slot id.
	fn next_id(&self) -> u64;

	/// Whether hydration is currently in progress (on SSR: emitting hydratable
	/// payloads; on the client: replaying server-emitted payloads).
	fn is_hydrating(&self) -> bool;

	/// Marks hydration active or complete.
	fn set_is_hydrating(&self, hydrating: bool);

	/// Writes a serialized payload (JSON) for hydration slot `id` during SSR.
	fn write_data(&self, id: u64, data: String);

	/// Spawns `fut` and writes its resolved serialized payload to hydration slot
	/// `id`, holding async SSR completion until settled.
	fn write_async(&self, id: u64, fut: crate::PinnedFuture<String>) {
		let _ = (id, fut);
	}

	/// Reads a serialized payload for hydration slot `id` during client
	/// hydration.
	fn read_data(&self, id: u64) -> Option<String>;

	/// Registers a pending async SSR task id (for suspense/async SSR settling).
	fn register_async_task(&self) -> u64;

	/// Marks a pending async SSR task as completed.
	fn complete_async_task(&self, task_id: u64);

	/// Number of in-flight async SSR tasks.
	fn pending_async_tasks(&self) -> usize;

	/// Drains all SSR-written hydration payloads keyed by slot id.
	fn take_all_data(&self) -> HashMap<u64, String>;
}

struct MemorySharedContextInner {
	browser: bool,
	hydrating: Mutex<bool>,
	next_id: Mutex<u64>,
	next_task: Mutex<u64>,
	pending_tasks: Mutex<Vec<u64>>,
	idle_wakers: Mutex<Vec<std::task::Waker>>,
	data: Mutex<HashMap<u64, String>>,
}

impl MemorySharedContextInner {
	fn register_async_task(&self) -> u64 {
		let mut id = self.next_task.lock();
		let current = *id;
		*id = id.wrapping_add(1);
		self.pending_tasks.lock().push(current);
		current
	}

	fn complete_async_task(&self, task_id: u64) {
		let became_idle = {
			let mut pending = self.pending_tasks.lock();
			pending.retain(|&id| id != task_id);
			pending.is_empty()
		};

		if became_idle {
			let wakers = std::mem::take(&mut *self.idle_wakers.lock());

			for waker in wakers {
				waker.wake();
			}
		}
	}
}

/// Default in-memory [`SharedContext`] implementation for SSR and browser
/// hydration.
pub struct MemorySharedContext {
	inner: Arc<MemorySharedContextInner>,
}

impl MemorySharedContext {
	/// Creates a server-side shared context ready to record hydration payloads.
	#[must_use]
	pub fn new_ssr() -> Arc<Self> {
		Arc::new(Self {
			inner: Arc::new(MemorySharedContextInner {
				browser: false,
				hydrating: Mutex::new(true),
				next_id: Mutex::new(0),
				next_task: Mutex::new(0),
				pending_tasks: Mutex::new(Vec::new()),
				idle_wakers: Mutex::new(Vec::new()),
				data: Mutex::new(HashMap::new()),
			}),
		})
	}

	/// Creates a server-side shared context for static (non-hydrating) renders.
	#[must_use]
	pub fn new_ssr_static() -> Arc<Self> {
		let ctx = Self::new_ssr();
		ctx.set_is_hydrating(false);
		ctx
	}

	/// Creates a browser-side hydration context seeded with server-serialized
	/// payloads.
	#[must_use]
	pub fn new_hydrate(initial_data: HashMap<u64, String>) -> Arc<Self> {
		Arc::new(Self {
			inner: Arc::new(MemorySharedContextInner {
				browser: true,
				hydrating: Mutex::new(true),
				next_id: Mutex::new(0),
				next_task: Mutex::new(0),
				pending_tasks: Mutex::new(Vec::new()),
				idle_wakers: Mutex::new(Vec::new()),
				data: Mutex::new(initial_data),
			}),
		})
	}

	/// Resolves once every pending async task registered on this context has
	/// completed.
	pub async fn wait_idle(&self) {
		struct WaitIdle<'a>(&'a MemorySharedContextInner);

		impl Future for WaitIdle<'_> {
			type Output = ();

			fn poll(
				self: std::pin::Pin<&mut Self>,
				cx: &mut std::task::Context<'_>,
			) -> std::task::Poll<()> {
				let pending = self.0.pending_tasks.lock();

				if pending.is_empty() {
					return std::task::Poll::Ready(());
				}

				self.0.idle_wakers.lock().push(cx.waker().clone());
				drop(pending);
				std::task::Poll::Pending
			}
		}

		WaitIdle(&self.inner).await;
	}
}

impl SharedContext for MemorySharedContext {
	fn is_browser(&self) -> bool {
		self.inner.browser
	}

	fn next_id(&self) -> u64 {
		let mut id = self.inner.next_id.lock();
		let current = *id;
		*id = id.wrapping_add(1);
		current
	}

	fn is_hydrating(&self) -> bool {
		*self.inner.hydrating.lock()
	}

	fn set_is_hydrating(&self, hydrating: bool) {
		*self.inner.hydrating.lock() = hydrating;
	}

	fn write_data(&self, id: u64, data: String) {
		self.inner.data.lock().insert(id, data);
	}

	fn write_async(&self, id: u64, fut: crate::PinnedFuture<String>) {
		if self.inner.browser {
			return;
		}

		let task_id = self.inner.register_async_task();
		let inner = Arc::clone(&self.inner);
		crate::executor::Executor::spawn(async move {
			let data = fut.await;
			inner.data.lock().insert(id, data);
			inner.complete_async_task(task_id);
		});
	}

	fn read_data(&self, id: u64) -> Option<String> {
		if !self.is_hydrating() {
			return None;
		}

		self.inner.data.lock().remove(&id)
	}

	fn register_async_task(&self) -> u64 {
		self.inner.register_async_task()
	}

	fn complete_async_task(&self, task_id: u64) {
		self.inner.complete_async_task(task_id);
	}

	fn pending_async_tasks(&self) -> usize {
		self.inner.pending_tasks.lock().len()
	}

	fn take_all_data(&self) -> HashMap<u64, String> {
		std::mem::take(&mut *self.inner.data.lock())
	}
}

struct OwnerInner {
	id: OwnerId,
	node_id: NodeId,
	defined_at: Option<&'static Location<'static>>,
	parent: Option<Weak<OwnerInner>>,
	state: Mutex<OwnerState>,
}

#[derive(Default)]
struct OwnerState {
	disposed: bool,
	children: Vec<Owner>,
	keys: Vec<ArenaKey>,
	cleanups: Vec<Box<dyn FnOnce() + Send>>,
	contexts: HashMap<TypeId, Arc<dyn Any + Send + Sync>>,
	shared_context: Option<Arc<dyn SharedContext>>,
}

/// Hierarchical lifetime owner for arena-allocated signals, effects, contexts,
/// and cleanup callbacks.
///
/// Cloning an [`Owner`] shares a reference to the same ownership node. Calling
/// [`Owner::cleanup`] disposes all child owners, runs `on_cleanup` hooks in
/// reverse order, and disposes every reactive handle created under this owner.
#[derive(Clone)]
pub struct Owner {
	inner: Arc<OwnerInner>,
}

thread_local! {
	#[cfg_attr(target_os = "android", expect(clippy::missing_const_for_thread_local, reason = "Android fallback TLS: rust-clippy#13422"))]
	static CURRENT_OWNER: RefCell<Option<Owner>> = const { RefCell::new(None) };
}

struct OwnerGuard {
	previous: Option<Owner>,
}

impl Drop for OwnerGuard {
	fn drop(&mut self) {
		CURRENT_OWNER.with_borrow_mut(|slot| *slot = self.previous.take());
	}
}

impl Owner {
	/// Creates a new [`Owner`], attaching it as a child of the current owner
	/// (if any).
	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	#[must_use]
	pub fn new() -> Self {
		let parent = Self::current();
		let owner = Self::create(parent.as_ref(), None, caller_location());

		if let Some(parent) = parent {
			parent.add_child(owner.clone());
		}

		owner
	}

	/// Creates a detached root [`Owner`] with no parent and an optional
	/// [`SharedContext`].
	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	#[must_use]
	pub fn new_root(shared_context: Option<Arc<dyn SharedContext>>) -> Self {
		Self::create(None, shared_context, caller_location())
	}

	fn create(
		parent: Option<&Self>,
		shared_context: Option<Arc<dyn SharedContext>>,
		location: Option<&'static Location<'static>>,
	) -> Self {
		let id = OwnerId::next();
		let node_id = NodeId::next();
		let shared = shared_context.or_else(|| parent.and_then(Self::shared_context));
		let inner = Arc::new(OwnerInner {
			id,
			node_id,
			defined_at: location,
			parent: parent.map(|p| Arc::downgrade(&p.inner)),
			state: Mutex::new(OwnerState {
				shared_context: shared,
				..OwnerState::default()
			}),
		});
		observer::emit_created(node_id, NodeKind::Owner, location, parent.map(Self::id));
		Self { inner }
	}

	/// Returns the currently active owner on this thread, if any.
	#[must_use]
	pub fn current() -> Option<Self> {
		CURRENT_OWNER.with_borrow(Clone::clone)
	}

	/// Returns the [`SharedContext`] attached to the current owner, if any.
	#[must_use]
	pub fn current_shared_context() -> Option<Arc<dyn SharedContext>> {
		Self::current().and_then(|owner| owner.shared_context())
	}

	/// Returns this owner's [`SharedContext`], if any.
	#[must_use]
	pub fn shared_context(&self) -> Option<Arc<dyn SharedContext>> {
		self.inner.state.lock().shared_context.clone()
	}

	/// Stable owner id.
	#[must_use]
	pub fn id(&self) -> OwnerId {
		self.inner.id
	}

	/// Node id for graph observation.
	#[must_use]
	pub fn node_id(&self) -> NodeId {
		self.inner.node_id
	}

	/// Source location where this owner was created.
	#[must_use]
	pub fn defined_at(&self) -> Option<&'static Location<'static>> {
		self.inner.defined_at
	}

	/// Returns this owner's ancestry chain from self up to the root owner.
	#[must_use]
	pub fn ancestry(&self) -> Vec<(OwnerId, Option<&'static Location<'static>>)> {
		let mut chain = Vec::new();
		let mut current = Some(Arc::clone(&self.inner));

		while let Some(node) = current {
			chain.push((node.id, node.defined_at));
			current = node.parent.as_ref().and_then(Weak::upgrade);
		}

		chain
	}

	/// Sets this owner as the active thread-local owner until replaced.
	pub fn set(&self) {
		CURRENT_OWNER.with_borrow_mut(|slot| *slot = Some(self.clone()));
	}

	/// Runs `fun` with this owner active on the current thread, restoring the
	/// previous owner afterward (even if `fun` panics).
	pub fn with<T>(&self, fun: impl FnOnce() -> T) -> T {
		let previous = CURRENT_OWNER.with_borrow_mut(|slot| slot.replace(self.clone()));
		let _guard = OwnerGuard { previous };
		fun()
	}

	/// Runs `fun` under this owner and cleans up any previous children/nodes
	/// afterward.
	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	pub fn with_cleanup<T>(&self, fun: impl FnOnce() -> T) -> T {
		let result = self.with(fun);
		self.cleanup();
		result
	}

	/// Creates a child owner attached to `self`.
	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	#[must_use]
	pub fn child(&self) -> Self {
		let child = Self::create(Some(self), None, caller_location());
		self.add_child(child.clone());
		child
	}

	/// Lets this owner see the contexts that `from` sees and it does not.
	///
	/// For an owner that must outlive the one it was made under: a child of
	/// `from` would be disposed with it, and an owner made elsewhere would not
	/// find what was provided there. A nearer context wins over a further one,
	/// and one this owner provides itself stays.
	#[doc(hidden)]
	pub fn inherit_contexts(&self, from: &Self) {
		let mut above = Vec::new();
		let mut current = Some(Arc::clone(&self.inner));

		while let Some(node) = current {
			above.push(node.id);
			current = node.parent.as_ref().and_then(Weak::upgrade);
		}

		let mut current = Some(Arc::clone(&from.inner));

		while let Some(node) = current
			&& !above.contains(&node.id)
		{
			let contexts = node.state.lock().contexts.clone();
			let mut state = self.inner.state.lock();

			for (ty, context) in contexts {
				state.contexts.entry(ty).or_insert(context);
			}

			drop(state);
			current = node.parent.as_ref().and_then(Weak::upgrade);
		}
	}

	fn add_child(&self, child: Self) {
		self.inner.state.lock().children.push(child);
	}

	pub(crate) fn register_key(&self, key: ArenaKey) {
		let mut state = self.inner.state.lock();

		if state.disposed {
			drop(state);
			arena_dispose(key);
		} else {
			state.keys.push(key);
		}
	}

	/// Disposes all child owners, runs cleanup callbacks in LIFO order, and
	/// disposes all arena-owned reactive handles created under this owner.
	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	pub fn cleanup(&self) {
		self.cleanup_at(caller_location());
	}

	fn cleanup_at(&self, trigger: Option<&'static Location<'static>>) {
		let (children, cleanups, keys) = {
			let mut state = self.inner.state.lock();
			if state.children.is_empty() && state.cleanups.is_empty() && state.keys.is_empty() {
				return;
			}

			(
				std::mem::take(&mut state.children),
				std::mem::take(&mut state.cleanups),
				std::mem::take(&mut state.keys),
			)
		};

		for child in children.into_iter().rev() {
			child.cleanup_at(trigger);
		}

		for cleanup in cleanups.into_iter().rev() {
			cleanup();
		}

		arena_dispose_batch(&keys, trigger);
	}

	/// Resets this owner in place between effect re-runs: disposes children,
	/// cleanups, arena keys, and run-scoped contexts while staying attached as
	/// a single child of its parent owner.
	pub(crate) fn reset_for_rerun(&self) {
		let (children, cleanups, keys) = {
			let mut state = self.inner.state.lock();
			if !state.contexts.is_empty() {
				state.contexts.clear();
			}
			if state.children.is_empty() && state.cleanups.is_empty() && state.keys.is_empty() {
				return;
			}

			(
				std::mem::take(&mut state.children),
				std::mem::take(&mut state.cleanups),
				std::mem::take(&mut state.keys),
			)
		};

		for child in children.into_iter().rev() {
			child.cleanup_at(None);
		}

		for cleanup in cleanups.into_iter().rev() {
			cleanup();
		}

		arena_dispose_batch(&keys, None);
	}

	/// Detaches this owner from its parent's children list when it ends before
	/// the parent owner cleans up.
	pub(crate) fn detach_from_parent(&self) {
		if let Some(parent) = self.inner.parent.as_ref().and_then(Weak::upgrade) {
			let mut state = parent.state.lock();
			state
				.children
				.retain(|child| !Arc::ptr_eq(&child.inner, &self.inner));
		}
	}

	#[cfg(test)]
	pub(crate) fn child_count(&self) -> usize {
		self.inner.state.lock().children.len()
	}

	/// Permanently disposes this owner (running [`Self::cleanup`] and clearing
	/// contexts).
	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	pub fn dispose(self) {
		let trigger = caller_location();
		self.detach_from_parent();
		self.cleanup_at(trigger);
		let mut state = self.inner.state.lock();
		state.disposed = true;
		state.contexts.clear();
		drop(state);

		if observer::has_observer() {
			observer::emit_disposed(&DisposalRecord {
				node: self.inner.node_id,
				kind: NodeKind::Owner,
				created_at: self.inner.defined_at.map(SourceSite::from_location),
				owner: self
					.inner
					.parent
					.as_ref()
					.and_then(Weak::upgrade)
					.map(|p| p.id),
				owner_defined_at: self
					.inner
					.parent
					.as_ref()
					.and_then(Weak::upgrade)
					.and_then(|p| p.defined_at)
					.map(SourceSite::from_location),
				disposed_tx: graph::current_tx(),
				disposed_at: trigger.map(SourceSite::from_location),
			});
		}
	}
}

impl Default for Owner {
	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn default() -> Self {
		Self::new()
	}
}

impl std::fmt::Debug for Owner {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.debug_struct("Owner")
			.field("id", &self.inner.id)
			.field("defined_at", &self.inner.defined_at)
			.finish()
	}
}

/// Provides a typed context value on the current [`Owner`], visible to it and
/// all descendant owners via [`use_context`].
pub fn provide_context<T: Send + Sync + 'static>(value: T) {
	if let Some(owner) = Owner::current() {
		owner
			.inner
			.state
			.lock()
			.contexts
			.insert(TypeId::of::<T>(), Arc::new(value));
	} else {
		let _ = value;
	}
}

/// Looks up a typed context value starting from the current [`Owner`] and
/// walking up through its parent owners.
#[must_use]
pub fn use_context<T: Clone + Send + Sync + 'static>() -> Option<T> {
	let mut current = Owner::current().map(|o| o.inner);

	while let Some(node) = current {
		let found = node.state.lock().contexts.get(&TypeId::of::<T>()).cloned();

		if let Some(any) = found
			&& let Ok(typed) = any.downcast::<T>()
		{
			return Some((*typed).clone());
		}
		current = node.parent.as_ref().and_then(Weak::upgrade);
	}

	None
}

/// Like [`use_context`], but panics with the caller's exact location and active
/// owner ancestry if the context type is missing.
#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
#[must_use]
pub fn expect_context<T: Clone + Send + Sync + 'static>() -> T {
	if let Some(value) = use_context::<T>() {
		return value;
	}

	let type_name = std::any::type_name::<T>();
	let ancestry = Owner::current().map(|o| o.ancestry());

	if let Some(loc) = caller_location() {
		panic!(
			"missing reactive context `{type_name}` at {}:{}:{} (owner ancestry: {ancestry:?})",
			loc.file(),
			loc.line(),
			loc.column(),
		);
	}

	panic!("missing reactive context `{type_name}` (owner ancestry: {ancestry:?})");
}

/// Registers a cleanup callback to run when the current [`Owner`] cleans up.
///
/// If no owner is currently active, the callback is dropped without running.
pub fn on_cleanup(fun: impl FnOnce() + Send + 'static) {
	if let Some(owner) = Owner::current() {
		let mut state = owner.inner.state.lock();

		if state.disposed {
			drop(state);
			fun();
		} else {
			state.cleanups.push(Box::new(fun));
		}
	} else {
		let _ = fun;
	}
}

/// Runs `fun` with `owner` active on the current thread.
pub fn with_owner<T>(owner: &Owner, fun: impl FnOnce() -> T) -> T {
	owner.with(fun)
}
