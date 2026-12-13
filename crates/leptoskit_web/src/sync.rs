//! Locks used inside `leptoskit_web`.
//!
//! Native targets and threaded Wasm use `parking_lot::Mutex`. Single-threaded
//! Wasm (`wasm32` without `atomics`) wraps `std::sync::Mutex` so browser
//! bundles do not compile or ship `parking_lot`'s thread-parking machinery.

#[cfg(not(all(target_arch = "wasm32", not(target_feature = "atomics"))))]
pub(crate) use parking_lot::Mutex;
#[cfg(all(target_arch = "wasm32", not(target_feature = "atomics")))]
pub(crate) use single_threaded::Mutex;

#[cfg(all(target_arch = "wasm32", not(target_feature = "atomics")))]
mod single_threaded {
	use std::sync::MutexGuard;
	use std::sync::PoisonError;

	/// A mutual exclusion lock with `parking_lot`'s non-poisoning API.
	#[derive(Debug, Default)]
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
	}
}
