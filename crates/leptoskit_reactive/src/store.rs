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
use std::collections::HashSet;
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

/// Maximum number of unique triggers deduplicated via linear scan before
/// switching [`TriggerBatch`] to a [`HashSet`] index.
const LINEAR_DEDUP_LIMIT: usize = 16;

#[derive(Default)]
struct TriggerNode {
	trigger: Option<ArcTrigger>,
	children: Vec<(usize, Self)>,
}

struct IndexedTriggerBatch {
	list: Vec<ArcTrigger>,
	seen: HashSet<NodeId>,
}

enum TriggerBatch {
	Empty,
	One(ArcTrigger),
	Many(Vec<ArcTrigger>),
	Indexed(Box<IndexedTriggerBatch>),
}

impl TriggerBatch {
	fn push(&mut self, trigger: &ArcTrigger, deduplicate: bool) {
		match self {
			Self::Empty => *self = Self::One(trigger.clone()),
			Self::One(first) => {
				if deduplicate && first.id() == trigger.id() {
					return;
				}

				let first = first.clone();
				*self = Self::Many(vec![first, trigger.clone()]);
			}
			Self::Many(list) => {
				if !deduplicate {
					list.push(trigger.clone());
					return;
				}

				let id = trigger.id();

				if list.len() <= LINEAR_DEDUP_LIMIT
					&& list.iter().any(|existing| existing.id() == id)
				{
					return;
				}

				if list.len() < LINEAR_DEDUP_LIMIT {
					list.push(trigger.clone());
					return;
				}

				self.promote_and_push(trigger, id);
			}
			Self::Indexed(indexed) => {
				if !deduplicate || indexed.seen.insert(trigger.id()) {
					indexed.list.push(trigger.clone());
				}
			}
		}
	}

	#[cold]
	#[inline(never)]
	fn promote_and_push(&mut self, trigger: &ArcTrigger, id: NodeId) {
		let Self::Many(list) = mem::replace(self, Self::Empty) else {
			return;
		};

		let mut seen = HashSet::with_capacity(list.len().saturating_mul(2));

		for existing in &list {
			seen.insert(existing.id());
		}

		let mut indexed = IndexedTriggerBatch { list, seen };

		if indexed.seen.insert(id) {
			indexed.list.push(trigger.clone());
		}

		*self = Self::Indexed(Box::new(indexed));
	}

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn dispatch(self) {
		let list = match self {
			Self::Empty => return,
			Self::One(trigger) => {
				trigger.notify();
				return;
			}
			Self::Many(list) => list,
			Self::Indexed(indexed) => indexed.list,
		};

		graph::batch(|| {
			for trigger in list {
				trigger.notify();
			}
		});
	}
}

impl TriggerNode {
	fn child(&self, segment: usize) -> Option<&Self> {
		self.children
			.iter()
			.find_map(|(key, child)| (*key == segment).then_some(child))
	}

	fn child_mut(&mut self, segment: usize) -> &mut Self {
		if let Some(pos) = self.children.iter().position(|(key, _)| *key == segment) {
			return &mut self.children[pos].1;
		}

		self.children.push((segment, Self::default()));
		&mut self
			.children
			.last_mut()
			.expect("just pushed trigger child")
			.1
	}

	fn collect_subtree(&self, out: &mut TriggerBatch, deduplicate: bool) {
		if let Some(trigger) = &self.trigger {
			out.push(trigger, deduplicate);
		}

		for (_, child) in &self.children {
			child.collect_subtree(out, deduplicate);
		}
	}

	fn collect_path(&self, path: &[usize], out: &mut TriggerBatch, deduplicate: bool) {
		let mut current = self;

		for &segment in path {
			if let Some(trigger) = &current.trigger {
				out.push(trigger, deduplicate);
			}

			let Some(next) = current.child(segment) else {
				return;
			};
			current = next;
		}

		current.collect_subtree(out, deduplicate);
	}
}

#[derive(Default)]
struct FieldTriggers {
	root: Mutex<TriggerNode>,
}

impl FieldTriggers {
	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn track(&self, path: &[usize]) {
		if !graph::has_active_observer() {
			return;
		}

		let trigger = {
			let mut root = self.root.lock();
			let mut current = &mut *root;

			for &segment in path {
				current = current.child_mut(segment);
			}

			current.trigger.get_or_insert_with(ArcTrigger::new).clone()
		};
		trigger.track();
	}

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn notify_path(&self, path: &[usize]) {
		let to_notify = {
			let root = self.root.lock();
			let mut out = TriggerBatch::Empty;
			root.collect_path(path, &mut out, false);
			out
		};

		to_notify.dispatch();
	}

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn notify_paths(&self, paths: &[StorePath]) {
		if paths.is_empty() {
			return;
		}

		let deduplicate = paths.len() > 1;
		let to_notify = {
			let root = self.root.lock();
			let mut out = TriggerBatch::Empty;

			for path in paths {
				root.collect_path(path, &mut out, deduplicate);
			}

			out
		};

		to_notify.dispatch();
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
			index,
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

	/// Tracks `path` and reads the current level in a single arena lookup when
	/// supported.
	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn try_track_and_read_level<U>(
		&self,
		path: &[usize],
		fun: impl FnOnce(&Self::Value) -> U,
	) -> Option<U> {
		self.track_path(path);
		self.try_read_level(fun)
	}

	/// Writes the current level and notifies `path` after dropping the write
	/// lock, in a single arena lookup when supported.
	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn try_write_and_notify_level<U>(
		&self,
		path: &[usize],
		fun: impl FnOnce(&mut Self::Value) -> U,
	) -> Option<U> {
		let out = self.try_write_level(fun)?;
		self.notify_path(path);
		Some(out)
	}

	/// Panics with causal provenance when disposed.
	fn panic_disposed(&self, op: &str, loc: Option<&'static Location<'static>>) -> !;

	/// Appends this level's path prefix onto `out`.
	fn extend_path(&self, out: &mut StorePath);

	/// Number of path segments owned by this store level and its ancestors.
	fn path_depth(&self) -> usize {
		0
	}

	/// Writes this level's path prefix into `out` and returns the number of
	/// segments written.
	fn fill_path(&self, _out: &mut [usize]) -> usize {
		0
	}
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

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn try_track_and_read_level<U>(
		&self,
		path: &[usize],
		fun: impl FnOnce(&Self::Value) -> U,
	) -> Option<U> {
		self.inner.triggers.track(path);
		Some(fun(&self.inner.value.read_recursive()))
	}

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn try_write_and_notify_level<U>(
		&self,
		path: &[usize],
		fun: impl FnOnce(&mut Self::Value) -> U,
	) -> Option<U> {
		let out = {
			let mut guard = self.inner.value.write();
			fun(&mut *guard)
		};
		self.inner.triggers.notify_path(path);
		Some(out)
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
			index,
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
		if !graph::has_active_observer() {
			return;
		}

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

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn try_track_and_read_level<U>(
		&self,
		path: &[usize],
		fun: impl FnOnce(&Self::Value) -> U,
	) -> Option<U> {
		let inner = arena_get::<StoreInner<T>>(self.key)?;
		inner.triggers.track(path);
		let guard = inner.value.read_recursive();
		Some(fun(&guard))
	}

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn try_write_and_notify_level<U>(
		&self,
		path: &[usize],
		fun: impl FnOnce(&mut Self::Value) -> U,
	) -> Option<U> {
		let inner = arena_get::<StoreInner<T>>(self.key)?;
		let out = {
			let mut guard = inner.value.write();
			fun(&mut guard)
		};
		inner.triggers.notify_path(path);
		Some(out)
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
		self.try_track_and_read_level(&[], fun)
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
		let Some(inner) = arena_get::<StoreInner<T>>(self.key) else {
			return;
		};
		let prev = {
			let mut guard = inner.value.write();
			mem::replace(&mut *guard, value)
		};
		drop(prev);
		inner.triggers.notify_path(&[]);
	}

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn try_set(&self, value: Self::Value) -> Option<Self::Value> {
		let Some(inner) = arena_get::<StoreInner<T>>(self.key) else {
			return Some(value);
		};
		let prev = {
			let mut guard = inner.value.write();
			mem::replace(&mut *guard, value)
		};
		drop(prev);
		inner.triggers.notify_path(&[]);
		None
	}
}

impl<T: Send + Sync + 'static> Update for Store<T> {
	type Value = T;

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn update(&self, fun: impl FnOnce(&mut Self::Value)) {
		let _ = self.try_write_and_notify_level(&[], fun);
	}

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn try_update<U>(&self, fun: impl FnOnce(&mut Self::Value) -> U) -> Option<U> {
		self.try_write_and_notify_level(&[], fun)
	}

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn maybe_update(&self, fun: impl FnOnce(&mut Self::Value) -> bool) -> bool {
		let Some(inner) = arena_get::<StoreInner<T>>(self.key) else {
			return false;
		};
		let changed = {
			let mut guard = inner.value.write();
			fun(&mut guard)
		};

		if changed {
			inner.triggers.notify_path(&[]);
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
	index: usize,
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
			index: self.index,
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
			index,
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
		let mut path = StorePath::with_capacity(self.path_depth());
		self.extend_path(&mut path);
		path
	}

	/// Runs `fun` with this subfield's full path slice, staying on the stack
	/// for depths up to 8 (zero heap allocation for typical stores).
	#[inline]
	fn with_path<R>(&self, fun: impl FnOnce(&[usize]) -> R) -> R {
		let depth = self.path_depth();

		if depth == 1 {
			return fun(&[self.index]);
		}

		if depth <= 8 {
			let mut buf = [0_usize; 8];
			let len = self.fill_path(&mut buf);

			return fun(&buf[..len]);
		}

		let path = self.full_path();
		fun(&path)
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

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn try_track_and_read_level<U>(
		&self,
		path: &[usize],
		fun: impl FnOnce(&Self::Value) -> U,
	) -> Option<U> {
		self.inner
			.try_track_and_read_level(path, |prev| fun((self.read)(prev)))
	}

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn try_write_and_notify_level<U>(
		&self,
		path: &[usize],
		fun: impl FnOnce(&mut Self::Value) -> U,
	) -> Option<U> {
		self.inner
			.try_write_and_notify_level(path, |prev| fun((self.write)(prev)))
	}

	fn panic_disposed(&self, op: &str, loc: Option<&'static Location<'static>>) -> ! {
		self.inner.panic_disposed(op, loc)
	}

	fn extend_path(&self, out: &mut StorePath) {
		self.inner.extend_path(out);
		out.push(self.index);
	}

	fn path_depth(&self) -> usize {
		self.inner.path_depth() + 1
	}

	fn fill_path(&self, out: &mut [usize]) -> usize {
		let written = self.inner.fill_path(out);

		if written < out.len() {
			out[written] = self.index;
			written + 1
		} else {
			written
		}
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
		if !graph::has_active_observer() {
			return;
		}

		self.with_path(|path| self.inner.track_path(path));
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
		self.with_path(|path| self.inner.notify_path(path));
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
		if !graph::has_active_observer() {
			return self.try_read_level(fun);
		}

		self.with_path(|path| self.try_track_and_read_level(path, fun))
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
		let _ = self.with_path(|path| self.try_write_and_notify_level(path, fun));
	}

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn try_update<U>(&self, fun: impl FnOnce(&mut Self::Value) -> U) -> Option<U> {
		self.with_path(|path| self.try_write_and_notify_level(path, fun))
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
