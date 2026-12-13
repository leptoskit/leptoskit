//! Fine-grained reactive stores ([`ArcStore`], [`Store`], [`Subfield`], and
//! [`PatchField`]).
//!
//! Each field path inside a store has its own [`ArcTrigger`]. Reading a field
//! subscribes only to that field's path; writing a field notifies that field,
//! its parent paths, and its child paths, but **never** its sibling fields.
//!
//! Calling [`ArcStore::patch`] / [`Store::patch`] applies a whole replacement
//! value and notifies only the field paths that actually changed.

use std::collections::BTreeMap;
use std::collections::HashMap;
use std::fmt;
use std::hash::BuildHasher;
use std::hash::Hash;
use std::marker::PhantomData;
use std::mem;
use std::panic::Location;
use std::sync::Arc;

use crate::graph;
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
use crate::signal::ArcTrigger;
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

/// A field path inside a store, encoded as zero-based field indices.
pub type StorePath = Vec<usize>;

#[derive(Default)]
struct FieldTriggers {
	triggers: Mutex<HashMap<StorePath, ArcTrigger>>,
}

impl FieldTriggers {
	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn track(&self, path: &[usize]) {
		let trigger = {
			let mut map = self.triggers.lock();
			if let Some(trigger) = map.get(path) {
				trigger.clone()
			} else {
				let trigger = ArcTrigger::new();
				map.insert(path.to_vec(), trigger.clone());
				trigger
			}
		};
		trigger.track();
	}

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn notify_path(&self, path: &[usize]) {
		let to_notify: Vec<ArcTrigger> = {
			let map = self.triggers.lock();
			map.iter()
				.filter(|(candidate, _)| {
					candidate.starts_with(path) || path.starts_with(candidate.as_slice())
				})
				.map(|(_, trigger)| trigger.clone())
				.collect()
		};

		if to_notify.is_empty() {
			return;
		}

		graph::batch(|| {
			for trigger in to_notify {
				trigger.notify();
			}
		});
	}

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn notify_paths(&self, paths: &[StorePath]) {
		if paths.is_empty() {
			return;
		}

		let to_notify: Vec<ArcTrigger> = {
			let map = self.triggers.lock();
			map.iter()
				.filter(|(candidate, _)| {
					paths.iter().any(|path| {
						candidate.starts_with(path.as_slice())
							|| path.starts_with(candidate.as_slice())
					})
				})
				.map(|(_, trigger)| trigger.clone())
				.collect()
		};

		if to_notify.is_empty() {
			return;
		}

		graph::batch(|| {
			for trigger in to_notify {
				trigger.notify();
			}
		});
	}
}

struct StoreInner<T> {
	id: NodeId,
	defined_at: Option<&'static Location<'static>>,
	value: RwLock<T>,
	triggers: FieldTriggers,
}

/// Trait implemented by types that can be diffed in-place via
/// [`ArcStore::patch`] / [`Store::patch`].
///
/// Only the field paths whose values changed are recorded in `changed`, so
/// unchanged sibling fields stay completely quiet.
pub trait PatchField {
	/// Applies `new` onto `self`, pushing every changed field path into
	/// `changed`.
	fn patch_field(&mut self, new: Self, path: &mut StorePath, changed: &mut Vec<StorePath>);
}

macro_rules! impl_patch_leaf {
	($($ty:ty),* $(,)?) => {
		$(
			impl PatchField for $ty {
				fn patch_field(
					&mut self,
					new: Self,
					path: &mut StorePath,
					changed: &mut Vec<StorePath>,
				) {
					if *self != new {
						*self = new;
						changed.push(path.clone());
					}
				}
			}
		)*
	};
}

macro_rules! impl_patch_float {
	($($ty:ty),* $(,)?) => {
		$(
			impl PatchField for $ty {
				fn patch_field(
					&mut self,
					new: Self,
					path: &mut StorePath,
					changed: &mut Vec<StorePath>,
				) {
					if self.to_bits() != new.to_bits() {
						*self = new;
						changed.push(path.clone());
					}
				}
			}
		)*
	};
}

impl_patch_leaf!(
	(),
	bool,
	char,
	i8,
	i16,
	i32,
	i64,
	i128,
	isize,
	u8,
	u16,
	u32,
	u64,
	u128,
	usize,
	String,
);

impl_patch_float!(f32, f64);

impl<T: PatchField> PatchField for Option<T> {
	fn patch_field(&mut self, new: Self, path: &mut StorePath, changed: &mut Vec<StorePath>) {
		match (self, new) {
			(Some(curr), Some(next)) => curr.patch_field(next, path, changed),
			(None, None) => {}
			(slot, next) => {
				*slot = next;
				changed.push(path.clone());
			}
		}
	}
}

impl<T: PartialEq> PatchField for Vec<T> {
	fn patch_field(&mut self, new: Self, path: &mut StorePath, changed: &mut Vec<StorePath>) {
		if *self != new {
			*self = new;
			changed.push(path.clone());
		}
	}
}

impl<T: PartialEq, const N: usize> PatchField for [T; N] {
	fn patch_field(&mut self, new: Self, path: &mut StorePath, changed: &mut Vec<StorePath>) {
		if *self != new {
			*self = new;
			changed.push(path.clone());
		}
	}
}

impl<K: Ord + PartialEq, V: PartialEq> PatchField for BTreeMap<K, V> {
	fn patch_field(&mut self, new: Self, path: &mut StorePath, changed: &mut Vec<StorePath>) {
		if *self != new {
			*self = new;
			changed.push(path.clone());
		}
	}
}

impl<K: Eq + Hash, V: PartialEq, S: BuildHasher> PatchField for HashMap<K, V, S> {
	fn patch_field(&mut self, new: Self, path: &mut StorePath, changed: &mut Vec<StorePath>) {
		if *self != new {
			*self = new;
			changed.push(path.clone());
		}
	}
}

impl<A: PatchField, B: PatchField> PatchField for (A, B) {
	fn patch_field(&mut self, new: Self, path: &mut StorePath, changed: &mut Vec<StorePath>) {
		path.push(0);
		self.0.patch_field(new.0, path, changed);
		path.pop();
		path.push(1);
		self.1.patch_field(new.1, path, changed);
		path.pop();
	}
}

/// Reference-counted fine-grained reactive store.
pub struct ArcStore<T> {
	inner: Arc<StoreInner<T>>,
}

impl<T> Clone for ArcStore<T> {
	fn clone(&self) -> Self {
		Self {
			inner: Arc::clone(&self.inner),
		}
	}
}

impl<T: Send + Sync + 'static> ArcStore<T> {
	/// Creates a new reference-counted store holding `value`.
	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	#[must_use]
	pub fn new(value: T) -> Self {
		let id = NodeId::next();
		let loc = caller_location();
		observer::emit_created(id, NodeKind::Store, loc, None);
		Self {
			inner: Arc::new(StoreInner {
				id,
				defined_at: loc,
				value: RwLock::new(value),
				triggers: FieldTriggers::default(),
			}),
		}
	}

	/// Stable node id.
	#[must_use]
	pub fn id(&self) -> NodeId {
		self.inner.id
	}

	/// Projects a reactive handle to one field of this store.
	#[must_use]
	pub fn subfield<F, Read, Write>(
		self,
		index: usize,
		read: Read,
		write: Write,
	) -> Subfield<Self, T, F, Read, Write>
	where
		Read: Fn(&T) -> &F + Send + Sync + 'static,
		Write: Fn(&mut T) -> &mut F + Send + Sync + 'static,
	{
		Subfield {
			inner: self,
			path: vec![index],
			read,
			write,
			_marker: PhantomData,
		}
	}

	/// Diffs `next` against the current store value, notifying only changed
	/// field paths.
	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	pub fn patch(&self, next: T)
	where
		T: PatchField,
	{
		let mut path = StorePath::new();
		let mut changed = Vec::new();
		{
			let mut guard = self.inner.value.write();
			guard.patch_field(next, &mut path, &mut changed);
		}
		self.inner.triggers.notify_paths(&changed);
	}
}

impl<T: Default + Send + Sync + 'static> Default for ArcStore<T> {
	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn default() -> Self {
		Self::new(T::default())
	}
}

impl<T: fmt::Debug + Send + Sync + 'static> fmt::Debug for ArcStore<T> {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.debug_struct("ArcStore")
			.field("id", &self.inner.id)
			.field("value", &*self.inner.value.read_recursive())
			.finish()
	}
}

impl<T: Send + Sync + 'static> DefinedAt for ArcStore<T> {
	fn defined_at(&self) -> Option<&'static Location<'static>> {
		self.inner.defined_at
	}
}

/// Internal accessor contract shared by [`ArcStore`], [`Store`], and
/// [`Subfield`].
pub trait StoreAccess: Clone + Send + Sync + 'static {
	/// Value type exposed at this store level.
	type Value: Send + Sync + 'static;

	/// Tracks reads on `path`.
	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn track_path(&self, path: &[usize]);

	/// Notifies writes on `path`.
	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn notify_path(&self, path: &[usize]);

	/// Borrows the current level immutably, returning `None` if disposed.
	fn try_read_level<U>(&self, fun: impl FnOnce(&Self::Value) -> U) -> Option<U>;

	/// Borrows the current level mutably, returning `None` if disposed.
	fn try_write_level<U>(&self, fun: impl FnOnce(&mut Self::Value) -> U) -> Option<U>;

	/// Panics with causal provenance when disposed.
	fn panic_disposed(&self, op: &str, loc: Option<&'static Location<'static>>) -> !;

	/// Appends this level's path prefix onto `out`.
	fn extend_path(&self, out: &mut StorePath);
}

impl<T: Send + Sync + 'static> StoreAccess for ArcStore<T> {
	type Value = T;

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn track_path(&self, path: &[usize]) {
		self.inner.triggers.track(path);
	}

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn notify_path(&self, path: &[usize]) {
		self.inner.triggers.notify_path(path);
	}

	fn try_read_level<U>(&self, fun: impl FnOnce(&Self::Value) -> U) -> Option<U> {
		Some(fun(&self.inner.value.read_recursive()))
	}

	fn try_write_level<U>(&self, fun: impl FnOnce(&mut Self::Value) -> U) -> Option<U> {
		Some(fun(&mut self.inner.value.write()))
	}

	fn panic_disposed(&self, op: &str, loc: Option<&'static Location<'static>>) -> ! {
		match loc {
			Some(loc) => unreachable!("ArcStore is never arena-disposed ({op} at {loc})"),
			None => unreachable!("ArcStore is never arena-disposed ({op})"),
		}
	}

	fn extend_path(&self, _out: &mut StorePath) {}
}

impl<T: Send + Sync + 'static> Track for ArcStore<T> {
	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn track(&self) {
		self.track_path(&[]);
	}
}

impl<T: Send + Sync + 'static> Notify for ArcStore<T> {
	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn notify(&self) {
		self.notify_path(&[]);
	}
}

impl<T: Send + Sync + 'static> WithUntracked for ArcStore<T> {
	type Value = T;

	fn try_with_untracked<U>(&self, fun: impl FnOnce(&Self::Value) -> U) -> Option<U> {
		self.try_read_level(fun)
	}

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn with_untracked<U>(&self, fun: impl FnOnce(&Self::Value) -> U) -> U {
		fun(&self.inner.value.read_recursive())
	}
}

impl<T: Send + Sync + 'static> With for ArcStore<T> {
	type Value = T;

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn try_with<U>(&self, fun: impl FnOnce(&Self::Value) -> U) -> Option<U> {
		self.track();
		self.try_read_level(fun)
	}

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn with<U>(&self, fun: impl FnOnce(&Self::Value) -> U) -> U {
		self.track();
		fun(&self.inner.value.read_recursive())
	}
}

impl<T: Clone + Send + Sync + 'static> GetUntracked for ArcStore<T> {
	type Value = T;

	fn try_get_untracked(&self) -> Option<Self::Value> {
		self.try_with_untracked(Clone::clone)
	}

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn get_untracked(&self) -> Self::Value {
		self.with_untracked(Clone::clone)
	}
}

impl<T: Clone + Send + Sync + 'static> Get for ArcStore<T> {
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

impl<T: Send + Sync + 'static> Set for ArcStore<T> {
	type Value = T;

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn set(&self, value: Self::Value) {
		let prev = {
			let mut guard = self.inner.value.write();
			mem::replace(&mut *guard, value)
		};
		drop(prev);
		self.notify_path(&[]);
	}

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn try_set(&self, value: Self::Value) -> Option<Self::Value> {
		self.set(value);
		None
	}
}

impl<T: Send + Sync + 'static> Update for ArcStore<T> {
	type Value = T;

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn update(&self, fun: impl FnOnce(&mut Self::Value)) {
		{
			let mut guard = self.inner.value.write();
			fun(&mut *guard);
		}
		self.notify_path(&[]);
	}

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn try_update<U>(&self, fun: impl FnOnce(&mut Self::Value) -> U) -> Option<U> {
		let out = {
			let mut guard = self.inner.value.write();
			fun(&mut *guard)
		};
		self.notify_path(&[]);
		Some(out)
	}

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn maybe_update(&self, fun: impl FnOnce(&mut Self::Value) -> bool) -> bool {
		let changed = {
			let mut guard = self.inner.value.write();
			fun(&mut *guard)
		};

		if changed {
			self.notify_path(&[]);
		}

		changed
	}
}

/// Arena-owned `Copy` fine-grained reactive store tied to the current
/// [`crate::Owner`].
pub struct Store<T: 'static> {
	key: ArenaKey,
	_marker: PhantomData<fn() -> T>,
}

impl<T: 'static> Clone for Store<T> {
	fn clone(&self) -> Self {
		*self
	}
}

impl<T: 'static> Copy for Store<T> {}

impl<T: Send + Sync + 'static> Store<T> {
	/// Creates a new arena-owned store under the current [`crate::Owner`].
	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	#[must_use]
	pub fn new(value: T) -> Self {
		let id = NodeId::next();
		let loc = caller_location();
		let inner = Arc::new(StoreInner {
			id,
			defined_at: loc,
			value: RwLock::new(value),
			triggers: FieldTriggers::default(),
		});
		let key = arena_insert(id, NodeKind::Store, loc, inner);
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

	/// Projects a reactive handle to one field of this store.
	#[must_use]
	pub fn subfield<F, Read, Write>(
		self,
		index: usize,
		read: Read,
		write: Write,
	) -> Subfield<Self, T, F, Read, Write>
	where
		Read: Fn(&T) -> &F + Send + Sync + 'static,
		Write: Fn(&mut T) -> &mut F + Send + Sync + 'static,
	{
		Subfield {
			inner: self,
			path: vec![index],
			read,
			write,
			_marker: PhantomData,
		}
	}

	/// Diffs `next` against the current store value, notifying only changed
	/// field paths.
	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	pub fn patch(&self, next: T)
	where
		T: PatchField,
	{
		let Some(inner) = arena_get::<StoreInner<T>>(self.key) else {
			return;
		};
		let mut path = StorePath::new();
		let mut changed = Vec::new();
		{
			let mut guard = inner.value.write();
			guard.patch_field(next, &mut path, &mut changed);
		}
		inner.triggers.notify_paths(&changed);
	}
}

impl<T: Default + Send + Sync + 'static> Default for Store<T> {
	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn default() -> Self {
		Self::new(T::default())
	}
}

impl<T: 'static> fmt::Debug for Store<T> {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.debug_tuple("Store")
			.field(&crate::owner::arena_node_id(self.key))
			.finish()
	}
}

impl<T: 'static> DefinedAt for Store<T> {
	fn defined_at(&self) -> Option<&'static Location<'static>> {
		arena_defined_at(self.key)
	}
}

impl<T: Send + Sync + 'static> StoreAccess for Store<T> {
	type Value = T;

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn track_path(&self, path: &[usize]) {
		if let Some(inner) = arena_get::<StoreInner<T>>(self.key) {
			inner.triggers.track(path);
		}
	}

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn notify_path(&self, path: &[usize]) {
		if let Some(inner) = arena_get::<StoreInner<T>>(self.key) {
			inner.triggers.notify_path(path);
		}
	}

	fn try_read_level<U>(&self, fun: impl FnOnce(&Self::Value) -> U) -> Option<U> {
		let inner = arena_get::<StoreInner<T>>(self.key)?;
		let guard = inner.value.read_recursive();
		Some(fun(&guard))
	}

	fn try_write_level<U>(&self, fun: impl FnOnce(&mut Self::Value) -> U) -> Option<U> {
		let inner = arena_get::<StoreInner<T>>(self.key)?;
		let mut guard = inner.value.write();
		Some(fun(&mut guard))
	}

	fn panic_disposed(&self, op: &str, loc: Option<&'static Location<'static>>) -> ! {
		panic_use_after_dispose(self.key, NodeKind::Store, op, loc)
	}

	fn extend_path(&self, _out: &mut StorePath) {}
}

impl<T: Send + Sync + 'static> Track for Store<T> {
	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn track(&self) {
		self.track_path(&[]);
	}
}

impl<T: Send + Sync + 'static> Notify for Store<T> {
	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn notify(&self) {
		self.notify_path(&[]);
	}
}

impl<T: Send + Sync + 'static> WithUntracked for Store<T> {
	type Value = T;

	fn try_with_untracked<U>(&self, fun: impl FnOnce(&Self::Value) -> U) -> Option<U> {
		self.try_read_level(fun)
	}

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn with_untracked<U>(&self, fun: impl FnOnce(&Self::Value) -> U) -> U {
		let Some(out) = self.try_read_level(fun) else {
			self.panic_disposed("with_untracked", caller_location());
		};
		out
	}
}

impl<T: Send + Sync + 'static> With for Store<T> {
	type Value = T;

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn try_with<U>(&self, fun: impl FnOnce(&Self::Value) -> U) -> Option<U> {
		self.track();
		self.try_read_level(fun)
	}

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn with<U>(&self, fun: impl FnOnce(&Self::Value) -> U) -> U {
		let Some(out) = self.try_with(fun) else {
			self.panic_disposed("with", caller_location());
		};
		out
	}
}

impl<T: Clone + Send + Sync + 'static> GetUntracked for Store<T> {
	type Value = T;

	fn try_get_untracked(&self) -> Option<Self::Value> {
		self.try_with_untracked(Clone::clone)
	}

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn get_untracked(&self) -> Self::Value {
		self.with_untracked(Clone::clone)
	}
}

impl<T: Clone + Send + Sync + 'static> Get for Store<T> {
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

impl<T: Send + Sync + 'static> Set for Store<T> {
	type Value = T;

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn set(&self, value: Self::Value) {
		if let Some(prev) = self.try_write_level(|slot| mem::replace(slot, value)) {
			drop(prev);
			self.notify_path(&[]);
		}
	}

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn try_set(&self, value: Self::Value) -> Option<Self::Value> {
		let mut value = Some(value);

		if let Some(prev) = self.try_write_level(|slot| mem::replace(slot, value.take().unwrap())) {
			drop(prev);
			self.notify_path(&[]);
			None
		} else {
			value
		}
	}
}

impl<T: Send + Sync + 'static> Update for Store<T> {
	type Value = T;

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn update(&self, fun: impl FnOnce(&mut Self::Value)) {
		if self.try_write_level(fun).is_some() {
			self.notify_path(&[]);
		}
	}

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn try_update<U>(&self, fun: impl FnOnce(&mut Self::Value) -> U) -> Option<U> {
		let out = self.try_write_level(fun)?;
		self.notify_path(&[]);
		Some(out)
	}

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn maybe_update(&self, fun: impl FnOnce(&mut Self::Value) -> bool) -> bool {
		let changed = self.try_write_level(fun).unwrap_or(false);

		if changed {
			self.notify_path(&[]);
		}

		changed
	}
}

impl<T: 'static> Dispose for Store<T> {
	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn dispose(self) {
		arena_dispose(self.key);
	}

	fn is_disposed(&self) -> bool {
		!arena_is_alive(self.key)
	}
}

/// A reactive projection to one field (or nested field) inside a [`Store`] or
/// [`ArcStore`].
pub struct Subfield<Inner, Prev, T, Read, Write> {
	inner: Inner,
	path: StorePath,
	read: Read,
	write: Write,
	_marker: PhantomData<fn() -> (Prev, T)>,
}

impl<Inner, Prev, T, Read, Write> Clone for Subfield<Inner, Prev, T, Read, Write>
where
	Inner: Clone,
	Read: Clone,
	Write: Clone,
{
	fn clone(&self) -> Self {
		Self {
			inner: self.inner.clone(),
			path: self.path.clone(),
			read: self.read.clone(),
			write: self.write.clone(),
			_marker: PhantomData,
		}
	}
}

impl<Inner, Prev, T, Read, Write> Subfield<Inner, Prev, T, Read, Write> {
	/// Constructs a reactive field projection over any [`StoreAccess`] handle.
	#[must_use]
	pub fn new(inner: Inner, index: usize, read: Read, write: Write) -> Self {
		Self {
			inner,
			path: vec![index],
			read,
			write,
			_marker: PhantomData,
		}
	}
}

impl<Inner, Prev, T, Read, Write> Subfield<Inner, Prev, T, Read, Write>
where
	Inner: StoreAccess<Value = Prev>,
	Prev: Send + Sync + 'static,
	T: Send + Sync + 'static,
	Read: Fn(&Prev) -> &T + Clone + Send + Sync + 'static,
	Write: Fn(&mut Prev) -> &mut T + Clone + Send + Sync + 'static,
{
	fn full_path(&self) -> StorePath {
		let mut path = StorePath::new();
		self.inner.extend_path(&mut path);
		path.extend_from_slice(&self.path);
		path
	}

	/// Projects further into a nested field of `T`.
	#[must_use]
	pub fn subfield<F, ReadF, WriteF>(
		self,
		index: usize,
		read: ReadF,
		write: WriteF,
	) -> Subfield<Self, T, F, ReadF, WriteF>
	where
		ReadF: Fn(&T) -> &F + Clone + Send + Sync + 'static,
		WriteF: Fn(&mut T) -> &mut F + Clone + Send + Sync + 'static,
	{
		Subfield::new(self, index, read, write)
	}

	/// Diffs `next` against this subfield's value and notifies only changed
	/// nested paths.
	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	pub fn patch(&self, next: T)
	where
		T: PatchField,
	{
		let mut path = self.full_path();
		let mut changed = Vec::new();

		if self
			.try_write_level(|slot| slot.patch_field(next, &mut path, &mut changed))
			.is_some()
		{
			graph::batch(|| {
				for changed_path in &changed {
					self.inner.notify_path(changed_path);
				}
			});
		}
	}
}

impl<Inner, Prev, T, Read, Write> StoreAccess for Subfield<Inner, Prev, T, Read, Write>
where
	Inner: StoreAccess<Value = Prev>,
	Prev: Send + Sync + 'static,
	T: Send + Sync + 'static,
	Read: Fn(&Prev) -> &T + Clone + Send + Sync + 'static,
	Write: Fn(&mut Prev) -> &mut T + Clone + Send + Sync + 'static,
{
	type Value = T;

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn track_path(&self, path: &[usize]) {
		self.inner.track_path(path);
	}

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn notify_path(&self, path: &[usize]) {
		self.inner.notify_path(path);
	}

	fn try_read_level<U>(&self, fun: impl FnOnce(&Self::Value) -> U) -> Option<U> {
		self.inner.try_read_level(|prev| fun((self.read)(prev)))
	}

	fn try_write_level<U>(&self, fun: impl FnOnce(&mut Self::Value) -> U) -> Option<U> {
		self.inner.try_write_level(|prev| fun((self.write)(prev)))
	}

	fn panic_disposed(&self, op: &str, loc: Option<&'static Location<'static>>) -> ! {
		self.inner.panic_disposed(op, loc)
	}

	fn extend_path(&self, out: &mut StorePath) {
		self.inner.extend_path(out);
		out.extend_from_slice(&self.path);
	}
}

impl<Inner, Prev, T, Read, Write> Track for Subfield<Inner, Prev, T, Read, Write>
where
	Inner: StoreAccess<Value = Prev>,
	Prev: Send + Sync + 'static,
	T: Send + Sync + 'static,
	Read: Fn(&Prev) -> &T + Clone + Send + Sync + 'static,
	Write: Fn(&mut Prev) -> &mut T + Clone + Send + Sync + 'static,
{
	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn track(&self) {
		let path = self.full_path();
		self.inner.track_path(&path);
	}
}

impl<Inner, Prev, T, Read, Write> Notify for Subfield<Inner, Prev, T, Read, Write>
where
	Inner: StoreAccess<Value = Prev>,
	Prev: Send + Sync + 'static,
	T: Send + Sync + 'static,
	Read: Fn(&Prev) -> &T + Clone + Send + Sync + 'static,
	Write: Fn(&mut Prev) -> &mut T + Clone + Send + Sync + 'static,
{
	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn notify(&self) {
		let path = self.full_path();
		self.inner.notify_path(&path);
	}
}

impl<Inner, Prev, T, Read, Write> WithUntracked for Subfield<Inner, Prev, T, Read, Write>
where
	Inner: StoreAccess<Value = Prev>,
	Prev: Send + Sync + 'static,
	T: Send + Sync + 'static,
	Read: Fn(&Prev) -> &T + Clone + Send + Sync + 'static,
	Write: Fn(&mut Prev) -> &mut T + Clone + Send + Sync + 'static,
{
	type Value = T;

	fn try_with_untracked<U>(&self, fun: impl FnOnce(&Self::Value) -> U) -> Option<U> {
		self.try_read_level(fun)
	}

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn with_untracked<U>(&self, fun: impl FnOnce(&Self::Value) -> U) -> U {
		let Some(out) = self.try_read_level(fun) else {
			self.panic_disposed("with_untracked", caller_location());
		};
		out
	}
}

impl<Inner, Prev, T, Read, Write> With for Subfield<Inner, Prev, T, Read, Write>
where
	Inner: StoreAccess<Value = Prev>,
	Prev: Send + Sync + 'static,
	T: Send + Sync + 'static,
	Read: Fn(&Prev) -> &T + Clone + Send + Sync + 'static,
	Write: Fn(&mut Prev) -> &mut T + Clone + Send + Sync + 'static,
{
	type Value = T;

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn try_with<U>(&self, fun: impl FnOnce(&Self::Value) -> U) -> Option<U> {
		self.track();
		self.try_read_level(fun)
	}

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn with<U>(&self, fun: impl FnOnce(&Self::Value) -> U) -> U {
		let Some(out) = self.try_with(fun) else {
			self.panic_disposed("with", caller_location());
		};
		out
	}
}

impl<Inner, Prev, T, Read, Write> GetUntracked for Subfield<Inner, Prev, T, Read, Write>
where
	Inner: StoreAccess<Value = Prev>,
	Prev: Send + Sync + 'static,
	T: Clone + Send + Sync + 'static,
	Read: Fn(&Prev) -> &T + Clone + Send + Sync + 'static,
	Write: Fn(&mut Prev) -> &mut T + Clone + Send + Sync + 'static,
{
	type Value = T;

	fn try_get_untracked(&self) -> Option<Self::Value> {
		self.try_with_untracked(Clone::clone)
	}

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn get_untracked(&self) -> Self::Value {
		self.with_untracked(Clone::clone)
	}
}

impl<Inner, Prev, T, Read, Write> Get for Subfield<Inner, Prev, T, Read, Write>
where
	Inner: StoreAccess<Value = Prev>,
	Prev: Send + Sync + 'static,
	T: Clone + Send + Sync + 'static,
	Read: Fn(&Prev) -> &T + Clone + Send + Sync + 'static,
	Write: Fn(&mut Prev) -> &mut T + Clone + Send + Sync + 'static,
{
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

impl<Inner, Prev, T, Read, Write> Set for Subfield<Inner, Prev, T, Read, Write>
where
	Inner: StoreAccess<Value = Prev>,
	Prev: Send + Sync + 'static,
	T: Send + Sync + 'static,
	Read: Fn(&Prev) -> &T + Clone + Send + Sync + 'static,
	Write: Fn(&mut Prev) -> &mut T + Clone + Send + Sync + 'static,
{
	type Value = T;

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn set(&self, value: Self::Value) {
		if let Some(prev) = self.try_write_level(|slot| mem::replace(slot, value)) {
			drop(prev);
			self.notify();
		}
	}

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn try_set(&self, value: Self::Value) -> Option<Self::Value> {
		let mut value = Some(value);

		if let Some(prev) = self.try_write_level(|slot| mem::replace(slot, value.take().unwrap())) {
			drop(prev);
			self.notify();
			None
		} else {
			value
		}
	}
}

impl<Inner, Prev, T, Read, Write> Update for Subfield<Inner, Prev, T, Read, Write>
where
	Inner: StoreAccess<Value = Prev>,
	Prev: Send + Sync + 'static,
	T: Send + Sync + 'static,
	Read: Fn(&Prev) -> &T + Clone + Send + Sync + 'static,
	Write: Fn(&mut Prev) -> &mut T + Clone + Send + Sync + 'static,
{
	type Value = T;

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn update(&self, fun: impl FnOnce(&mut Self::Value)) {
		if self.try_write_level(fun).is_some() {
			self.notify();
		}
	}

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn try_update<U>(&self, fun: impl FnOnce(&mut Self::Value) -> U) -> Option<U> {
		let out = self.try_write_level(fun)?;
		self.notify();
		Some(out)
	}

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn maybe_update(&self, fun: impl FnOnce(&mut Self::Value) -> bool) -> bool {
		let changed = self.try_write_level(fun).unwrap_or(false);

		if changed {
			self.notify();
		}

		changed
	}
}

trait DynField<T>: Send + Sync {
	fn dyn_track(&self);
	fn dyn_notify(&self);
	fn dyn_try_read(&self, fun: &mut dyn FnMut(&T)) -> bool;
	fn dyn_try_write(&self, fun: &mut dyn FnMut(&mut T)) -> bool;
	fn dyn_panic_disposed(&self, op: &str, loc: Option<&'static Location<'static>>) -> !;
}

impl<S> DynField<S::Value> for S
where
	S: StoreAccess + Track + Notify + Send + Sync + 'static,
	S::Value: Send + Sync + 'static,
{
	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn dyn_track(&self) {
		Track::track(self);
	}

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn dyn_notify(&self) {
		Notify::notify(self);
	}

	fn dyn_try_read(&self, fun: &mut dyn FnMut(&S::Value)) -> bool {
		self.try_read_level(|value| fun(value)).is_some()
	}

	fn dyn_try_write(&self, fun: &mut dyn FnMut(&mut S::Value)) -> bool {
		self.try_write_level(|value| fun(value)).is_some()
	}

	fn dyn_panic_disposed(&self, op: &str, loc: Option<&'static Location<'static>>) -> ! {
		StoreAccess::panic_disposed(self, op, loc)
	}
}

/// Type-erased, reference-counted reactive handle to any store or [`Subfield`]
/// of type `T`.
pub struct ArcField<T> {
	inner: Arc<dyn DynField<T>>,
}

impl<T> Clone for ArcField<T> {
	fn clone(&self) -> Self {
		Self {
			inner: Arc::clone(&self.inner),
		}
	}
}

impl<T> fmt::Debug for ArcField<T> {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.debug_struct("ArcField").finish_non_exhaustive()
	}
}

impl<T: Send + Sync + 'static> ArcField<T> {
	/// Wraps any reactive store or [`Subfield`] handle into a type-erased
	/// [`ArcField`].
	pub fn new<S>(field: S) -> Self
	where
		S: StoreAccess<Value = T> + Track + Notify + Send + Sync + 'static,
	{
		Self {
			inner: Arc::new(field),
		}
	}
}

impl<Inner, Prev, T, Read, Write> From<Subfield<Inner, Prev, T, Read, Write>> for ArcField<T>
where
	Inner: StoreAccess<Value = Prev>,
	Prev: Send + Sync + 'static,
	T: Send + Sync + 'static,
	Read: Fn(&Prev) -> &T + Clone + Send + Sync + 'static,
	Write: Fn(&mut Prev) -> &mut T + Clone + Send + Sync + 'static,
{
	fn from(field: Subfield<Inner, Prev, T, Read, Write>) -> Self {
		Self::new(field)
	}
}

impl<T: Send + Sync + 'static> From<ArcStore<T>> for ArcField<T> {
	fn from(store: ArcStore<T>) -> Self {
		Self::new(store)
	}
}

impl<T: Send + Sync + 'static> From<Store<T>> for ArcField<T> {
	fn from(store: Store<T>) -> Self {
		Self::new(store)
	}
}

impl<T: Send + Sync + 'static> Track for ArcField<T> {
	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn track(&self) {
		self.inner.dyn_track();
	}
}

impl<T: Send + Sync + 'static> Notify for ArcField<T> {
	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn notify(&self) {
		self.inner.dyn_notify();
	}
}

impl<T: Send + Sync + 'static> WithUntracked for ArcField<T> {
	type Value = T;

	fn try_with_untracked<U>(&self, fun: impl FnOnce(&Self::Value) -> U) -> Option<U> {
		let mut fun = Some(fun);
		let mut out = None;
		self.inner.dyn_try_read(&mut |value| {
			if let Some(f) = fun.take() {
				out = Some(f(value));
			}
		});
		out
	}

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn with_untracked<U>(&self, fun: impl FnOnce(&Self::Value) -> U) -> U {
		let Some(out) = self.try_with_untracked(fun) else {
			self.inner
				.dyn_panic_disposed("with_untracked", caller_location());
		};
		out
	}
}

impl<T: Send + Sync + 'static> With for ArcField<T> {
	type Value = T;

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn try_with<U>(&self, fun: impl FnOnce(&Self::Value) -> U) -> Option<U> {
		self.inner.dyn_track();
		self.try_with_untracked(fun)
	}

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn with<U>(&self, fun: impl FnOnce(&Self::Value) -> U) -> U {
		let Some(out) = self.try_with(fun) else {
			self.inner.dyn_panic_disposed("with", caller_location());
		};
		out
	}
}

impl<T: Clone + Send + Sync + 'static> GetUntracked for ArcField<T> {
	type Value = T;

	fn try_get_untracked(&self) -> Option<Self::Value> {
		self.try_with_untracked(Clone::clone)
	}

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn get_untracked(&self) -> Self::Value {
		self.with_untracked(Clone::clone)
	}
}

impl<T: Clone + Send + Sync + 'static> Get for ArcField<T> {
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

impl<T: Send + Sync + 'static> Set for ArcField<T> {
	type Value = T;

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn set(&self, value: Self::Value) {
		let mut value = Some(value);
		let mut prev = None;
		let written = self.inner.dyn_try_write(&mut |slot| {
			if let Some(next) = value.take() {
				prev = Some(mem::replace(slot, next));
			}
		});
		drop(prev);

		if written {
			self.inner.dyn_notify();
		}
	}

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn try_set(&self, value: Self::Value) -> Option<Self::Value> {
		let mut value = Some(value);
		let mut prev = None;
		let written = self.inner.dyn_try_write(&mut |slot| {
			if let Some(next) = value.take() {
				prev = Some(mem::replace(slot, next));
			}
		});
		drop(prev);

		if written {
			self.inner.dyn_notify();
			None
		} else {
			value
		}
	}
}

impl<T: Send + Sync + 'static> Update for ArcField<T> {
	type Value = T;

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn update(&self, fun: impl FnOnce(&mut Self::Value)) {
		let mut fun = Some(fun);
		if self.inner.dyn_try_write(&mut |slot| {
			if let Some(f) = fun.take() {
				f(slot);
			}
		}) {
			self.inner.dyn_notify();
		}
	}

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn try_update<U>(&self, fun: impl FnOnce(&mut Self::Value) -> U) -> Option<U> {
		let mut fun = Some(fun);
		let mut out = None;
		let written = self.inner.dyn_try_write(&mut |slot| {
			if let Some(f) = fun.take() {
				out = Some(f(slot));
			}
		});

		if written {
			self.inner.dyn_notify();
		}

		out
	}

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn maybe_update(&self, fun: impl FnOnce(&mut Self::Value) -> bool) -> bool {
		let mut fun = Some(fun);
		let mut changed = false;
		let _ = self.inner.dyn_try_write(&mut |slot| {
			if let Some(f) = fun.take() {
				changed = f(slot);
			}
		});

		if changed {
			self.inner.dyn_notify();
		}

		changed
	}
}
