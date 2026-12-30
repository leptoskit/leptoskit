//! Thread-safe reactive cells whose reads wait on concurrent writes.
//!
//! `reactive_graph`'s `ArcRwSignal` acquires its inner `RwLock` with
//! `try_read` (via `guardian::ArcRwLockReadGuardian::try_take`) and turns
//! `WouldBlock` into `None`. On a multi-threaded runtime — such as SSR
//! rendering a query while its spawned fetch settles on another worker —
//! `.get()` and `.with()` then panic with a misleading "already been disposed"
//! message even though `ArcRwSignal` is never disposed.
//!
//! Storing the value behind [`parking_lot::RwLock`] alongside an
//! [`ArcTrigger`] preserves fine-grained leptos tracking while making reads
//! block briefly for any in-progress write and dropping replaced values
//! outside the lock.

use std::fmt;
use std::mem;

use leptoskit_reactive::ArcTrigger;
use leptoskit_reactive::Notify;
use leptoskit_reactive::Track;
use parking_lot::RwLock;

/// A fine-grained reactive value safe to read and write concurrently across
/// threads.
pub(crate) struct ReactiveCell<T> {
	value: RwLock<T>,
	trigger: ArcTrigger,
}

impl<T> ReactiveCell<T> {
	#[track_caller]
	pub(crate) fn new(value: T) -> Self {
		Self {
			value: RwLock::new(value),
			trigger: ArcTrigger::new(),
		}
	}

	/// Subscribes the current reactive observer and reads the value by
	/// reference.
	#[track_caller]
	pub(crate) fn with<R>(&self, read: impl FnOnce(&T) -> R) -> R {
		self.trigger.track();
		// Recursive read lock lets a caller's closure read the same cell again
		// without deadlocking behind a queued writer.
		read(&self.value.read_recursive())
	}

	/// Reads the value by reference without subscribing.
	pub(crate) fn with_untracked<R>(&self, read: impl FnOnce(&T) -> R) -> R {
		read(&self.value.read_recursive())
	}

	/// Subscribes the current reactive observer and clones the value.
	#[track_caller]
	pub(crate) fn get(&self) -> T
	where
		T: Clone,
	{
		self.trigger.track();
		self.value.read_recursive().clone()
	}

	/// Clones the value without subscribing.
	pub(crate) fn get_untracked(&self) -> T
	where
		T: Clone,
	{
		self.value.read_recursive().clone()
	}

	/// Replaces the value, dropping the previous value outside the lock before
	/// notifying subscribers.
	pub(crate) fn set(&self, value: T) {
		let previous = {
			let mut guard = self.value.write();
			mem::replace(&mut *guard, value)
		};
		drop(previous);
		self.trigger.notify();
	}

	/// Replaces the value only when `should_replace` returns `true`, dropping
	/// the previous value outside the lock before notifying subscribers.
	pub(crate) fn replace_if(&self, value: T, should_replace: impl FnOnce(&T) -> bool) {
		let previous = {
			let mut guard = self.value.write();
			if !should_replace(&guard) {
				return;
			}

			mem::replace(&mut *guard, value)
		};
		drop(previous);
		self.trigger.notify();
	}

	/// Replaces the value when it differs from the current one, returning the
	/// previous value when a change took place.
	pub(crate) fn replace_if_changed(&self, value: T) -> Option<T>
	where
		T: PartialEq,
	{
		let previous = {
			let mut guard = self.value.write();
			if *guard == value {
				return None;
			}

			mem::replace(&mut *guard, value)
		};
		self.trigger.notify();
		Some(previous)
	}

	/// Mutates the value in place, notifying subscribers only when `update`
	/// returns `true`.
	pub(crate) fn maybe_update(&self, update: impl FnOnce(&mut T) -> bool) {
		let changed = {
			let mut guard = self.value.write();
			update(&mut guard)
		};

		if changed {
			self.trigger.notify();
		}
	}
}

impl<T> fmt::Debug for ReactiveCell<T> {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.write_str("ReactiveCell(..)")
	}
}
