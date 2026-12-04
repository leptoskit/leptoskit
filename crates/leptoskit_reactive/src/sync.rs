//! The locks the reactive graph keeps its state behind.
//!
//! Native targets, and Wasm built with threads, use `parking_lot`, whose
//! read locks may be taken again on a thread that already holds one.
//!
//! Single-threaded Wasm (`wasm32` without the `atomics` target feature)
//! uses the standard library's locks instead. There they are a plain counter
//! and no thread can ever wait on one, so every read lock is already
//! recursive, and the module leaves out `parking_lot`'s parking machinery,
//! which a browser client would otherwise download for nothing.

#[cfg(not(all(target_arch = "wasm32", not(target_feature = "atomics"))))]
pub(crate) use parking_lot::Mutex;
#[cfg(not(all(target_arch = "wasm32", not(target_feature = "atomics"))))]
pub(crate) use parking_lot::RwLock;
#[cfg(all(target_arch = "wasm32", not(target_feature = "atomics")))]
pub(crate) use single_threaded::Mutex;
#[cfg(all(target_arch = "wasm32", not(target_feature = "atomics")))]
pub(crate) use single_threaded::RwLock;

#[cfg(all(target_arch = "wasm32", not(target_feature = "atomics")))]
mod single_threaded {
	use std::sync::MutexGuard;
	use std::sync::PoisonError;
	use std::sync::RwLockReadGuard;
	use std::sync::RwLockWriteGuard;

	/// A mutual exclusion lock with `parking_lot`'s API: locking never
	/// reports poisoning.
	#[derive(Default)]
	pub(crate) struct Mutex<T: ?Sized>(std::sync::Mutex<T>);

	impl<T> Mutex<T> {
		pub(crate) const fn new(value: T) -> Self {
			Self(std::sync::Mutex::new(value))
		}
	}

	impl<T: ?Sized> Mutex<T> {
		pub(crate) fn lock(&self) -> MutexGuard<'_, T> {
			self.0.lock().unwrap_or_else(PoisonError::into_inner)
		}

		pub(crate) fn get_mut(&mut self) -> &mut T {
			self.0.get_mut().unwrap_or_else(PoisonError::into_inner)
		}
	}

	/// A reader-writer lock with `parking_lot`'s API: locking never reports
	/// poisoning.
	#[derive(Default)]
	pub(crate) struct RwLock<T: ?Sized>(std::sync::RwLock<T>);

	impl<T> RwLock<T> {
		pub(crate) const fn new(value: T) -> Self {
			Self(std::sync::RwLock::new(value))
		}
	}

	impl<T: ?Sized> RwLock<T> {
		pub(crate) fn read(&self) -> RwLockReadGuard<'_, T> {
			self.0.read().unwrap_or_else(PoisonError::into_inner)
		}

		/// A read lock that may be taken while this thread already holds one.
		/// With a single thread no writer can be waiting, so this is
		/// [`RwLock::read`].
		pub(crate) fn read_recursive(&self) -> RwLockReadGuard<'_, T> {
			self.read()
		}

		pub(crate) fn write(&self) -> RwLockWriteGuard<'_, T> {
			self.0.write().unwrap_or_else(PoisonError::into_inner)
		}
	}
}
