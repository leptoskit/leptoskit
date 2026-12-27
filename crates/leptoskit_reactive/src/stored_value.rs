//! Non-reactive arena-owned storage ([`StoredValue`] and [`LocalStoredValue`]).

use std::any::Any;
use std::cell::RefCell;
use std::fmt;
use std::marker::PhantomData;
use std::mem;
use std::panic::Location;
use std::sync::Arc;

use crate::id::NodeId;
use crate::id::NodeKind;
use crate::id::caller_location;
use crate::owner::ArenaKey;
use crate::owner::arena_defined_at;
use crate::owner::arena_dispose;
use crate::owner::arena_get;
use crate::owner::arena_insert;
use crate::owner::arena_is_alive;
use crate::owner::on_cleanup;
use crate::owner::panic_use_after_dispose;
use crate::sync::Mutex;
use crate::sync::RwLock;
use crate::traits::DefinedAt;
use crate::traits::Dispose;
use crate::traits::GetValue;
use crate::traits::SetValue;
use crate::traits::UpdateValue;
use crate::traits::WithValue;

struct StoredInner<T> {
	value: RwLock<T>,
}

/// Arena-owned `Copy` non-reactive value tied to the current [`crate::Owner`].
///
/// Reading or writing a [`StoredValue`] never subscribes or notifies any
/// reactive observer.
pub struct StoredValue<T> {
	key: ArenaKey,
	_marker: PhantomData<fn() -> T>,
}

impl<T> Clone for StoredValue<T> {
	fn clone(&self) -> Self {
		*self
	}
}

impl<T> Copy for StoredValue<T> {}

impl<T> PartialEq for StoredValue<T> {
	fn eq(&self, other: &Self) -> bool {
		self.key == other.key
	}
}

impl<T> Eq for StoredValue<T> {}

impl<T> std::hash::Hash for StoredValue<T> {
	fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
		self.key.hash(state);
	}
}

impl<T: Send + Sync + 'static> StoredValue<T> {
	/// Stores `value` in the arena under the current [`crate::Owner`].
	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	#[must_use]
	pub fn new(value: T) -> Self {
		let id = NodeId::next();
		let loc = caller_location();
		let inner = Arc::new(StoredInner {
			value: RwLock::new(value),
		});
		let key = arena_insert(id, NodeKind::StoredValue, loc, inner);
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

impl<T: Default + Send + Sync + 'static> Default for StoredValue<T> {
	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn default() -> Self {
		Self::new(T::default())
	}
}

impl<T> fmt::Debug for StoredValue<T> {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.debug_tuple("StoredValue")
			.field(&crate::owner::arena_node_id(self.key))
			.finish()
	}
}

impl<T: 'static> DefinedAt for StoredValue<T> {
	fn defined_at(&self) -> Option<&'static Location<'static>> {
		arena_defined_at(self.key)
	}
}

impl<T: Send + Sync + 'static> WithValue for StoredValue<T> {
	type Value = T;

	fn try_with_value<U>(&self, fun: impl FnOnce(&Self::Value) -> U) -> Option<U> {
		let inner = arena_get::<StoredInner<T>>(self.key)?;
		let guard = inner.value.read_recursive();
		Some(fun(&guard))
	}

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn with_value<U>(&self, fun: impl FnOnce(&Self::Value) -> U) -> U {
		let Some(inner) = arena_get::<StoredInner<T>>(self.key) else {
			panic_use_after_dispose(
				self.key,
				NodeKind::StoredValue,
				"with_value",
				caller_location(),
			);
		};
		let guard = inner.value.read_recursive();
		fun(&guard)
	}
}

impl<T: Clone + Send + Sync + 'static> GetValue for StoredValue<T> {
	type Value = T;

	fn try_get_value(&self) -> Option<Self::Value> {
		self.try_with_value(Clone::clone)
	}

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn get_value(&self) -> Self::Value {
		self.with_value(Clone::clone)
	}
}

impl<T: Send + Sync + 'static> SetValue for StoredValue<T> {
	type Value = T;

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn set_value(&self, value: Self::Value) {
		let Some(inner) = arena_get::<StoredInner<T>>(self.key) else {
			return;
		};
		let previous = {
			let mut guard = inner.value.write();
			mem::replace(&mut *guard, value)
		};
		drop(previous);
	}

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn try_set_value(&self, value: Self::Value) -> Option<Self::Value> {
		let Some(inner) = arena_get::<StoredInner<T>>(self.key) else {
			return Some(value);
		};
		let previous = {
			let mut guard = inner.value.write();
			mem::replace(&mut *guard, value)
		};
		drop(previous);
		None
	}
}

impl<T: Send + Sync + 'static> UpdateValue for StoredValue<T> {
	type Value = T;

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn update_value(&self, fun: impl FnOnce(&mut Self::Value)) {
		let Some(inner) = arena_get::<StoredInner<T>>(self.key) else {
			return;
		};
		let mut guard = inner.value.write();
		fun(&mut *guard);
	}

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn try_update_value<U>(&self, fun: impl FnOnce(&mut Self::Value) -> U) -> Option<U> {
		let inner = arena_get::<StoredInner<T>>(self.key)?;
		let mut guard = inner.value.write();
		Some(fun(&mut *guard))
	}
}

impl<T: 'static> Dispose for StoredValue<T> {
	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn dispose(self) {
		arena_dispose(self.key);
	}

	fn is_disposed(&self) -> bool {
		!arena_is_alive(self.key)
	}
}

// ---------------------------------------------------------------------------
// Thread-local storage for !Send values (e.g. browser DOM handles / Closures)
// ---------------------------------------------------------------------------
struct LocalEntry {
	generation: u32,
	value: Option<Box<dyn Any>>,
}

type PendingDispose = Arc<Mutex<Vec<(u32, u32)>>>;

struct LocalArena {
	entries: Vec<LocalEntry>,
	free: Vec<u32>,
	pending_dispose: PendingDispose,
}

impl LocalArena {
	fn new() -> Self {
		Self {
			entries: Vec::new(),
			free: Vec::new(),
			pending_dispose: Arc::new(Mutex::new(Vec::new())),
		}
	}

	fn drain_pending(&mut self) {
		let pending = mem::take(&mut *self.pending_dispose.lock());

		for (slot, generation) in pending {
			self.remove(slot, generation);
		}
	}

	fn insert(&mut self, value: Box<dyn Any>) -> (u32, u32, PendingDispose) {
		self.drain_pending();
		let pending = Arc::clone(&self.pending_dispose);

		if let Some(slot) = self.free.pop() {
			let entry = &mut self.entries[slot as usize];
			entry.generation = entry.generation.wrapping_add(1).max(1);
			entry.value = Some(value);

			return (slot, entry.generation, pending);
		}

		let slot = u32::try_from(self.entries.len()).expect("local arena slot capacity");

		self.entries.push(LocalEntry {
			generation: 1,
			value: Some(value),
		});
		(slot, 1, pending)
	}

	fn remove(&mut self, slot: u32, generation: u32) {
		if let Some(entry) = self.entries.get_mut(slot as usize)
			&& entry.generation == generation
			&& entry.value.take().is_some()
		{
			entry.generation = entry.generation.wrapping_add(1).max(1);
			self.free.push(slot);
		}
	}
}

thread_local! {
	static LOCAL_ARENA: RefCell<LocalArena> = RefCell::new(LocalArena::new());
}

/// Thread-local arena-owned `Copy` storage for `!Send` values (such as browser
/// `web_sys` elements, event listeners, or `Closure`s).
pub struct LocalStoredValue<T> {
	slot: u32,
	generation: u32,
	_marker: PhantomData<*const T>,
}

impl<T> Clone for LocalStoredValue<T> {
	fn clone(&self) -> Self {
		*self
	}
}

impl<T> Copy for LocalStoredValue<T> {}

impl<T: 'static> LocalStoredValue<T> {
	/// Stores a `!Send` value in the current thread's arena, cleaned up with
	/// the active [`crate::Owner`].
	#[must_use]
	pub fn new(value: T) -> Self {
		let (slot, generation, pending) =
			LOCAL_ARENA.with_borrow_mut(|arena| arena.insert(Box::new(value)));
		on_cleanup(move || {
			pending.lock().push((slot, generation));
		});
		Self {
			slot,
			generation,
			_marker: PhantomData,
		}
	}

	/// Borrows the stored value, returning `None` if disposed or accessed from
	/// another thread.
	pub fn try_with_value<U>(&self, fun: impl FnOnce(&T) -> U) -> Option<U> {
		LOCAL_ARENA.with_borrow_mut(LocalArena::drain_pending);
		LOCAL_ARENA.with_borrow(|arena| {
			let entry = arena.entries.get(self.slot as usize)?;
			if entry.generation != self.generation {
				return None;
			}

			let typed = entry.value.as_ref()?.downcast_ref::<T>()?;
			Some(fun(typed))
		})
	}

	/// Mutates the stored value in place, returning `None` if disposed.
	pub fn try_update_value<U>(&self, fun: impl FnOnce(&mut T) -> U) -> Option<U> {
		LOCAL_ARENA.with_borrow_mut(|arena| {
			arena.drain_pending();
			let entry = arena.entries.get_mut(self.slot as usize)?;
			if entry.generation != self.generation {
				return None;
			}

			let typed = entry.value.as_mut()?.downcast_mut::<T>()?;
			Some(fun(typed))
		})
	}

	/// Disposes this local value immediately on the owning thread.
	pub fn dispose(self) {
		LOCAL_ARENA.with_borrow_mut(|arena| arena.remove(self.slot, self.generation));
	}
}
