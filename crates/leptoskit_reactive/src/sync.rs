//! The locks the reactive graph keeps its state behind.
//!
//! Native targets, and Wasm built with threads, use `parking_lot`, whose
//! read locks may be taken again on a thread that already holds one.
//!
//! Single-threaded Wasm (`wasm32` without the `atomics` target feature)
//! wraps [`std::cell::RefCell`] instead. There is only one thread of
//! execution, so no thread can ever wait on a lock, recursive shared borrows
//! are built in, and browser/guest clients leave out both `parking_lot`'s
//! parking machinery and `std::sync` poisoning overhead.

#[cfg(not(all(target_arch = "wasm32", not(target_feature = "atomics"))))]
pub use parking_lot::Mutex;
#[cfg(not(all(target_arch = "wasm32", not(target_feature = "atomics"))))]
pub use parking_lot::RwLock;
#[cfg(all(target_arch = "wasm32", not(target_feature = "atomics")))]
pub use single_threaded::Mutex;
#[cfg(all(target_arch = "wasm32", not(target_feature = "atomics")))]
pub use single_threaded::RwLock;

#[cfg(all(target_arch = "wasm32", not(target_feature = "atomics")))]
#[allow(
	unsafe_code,
	reason = "wasm32 without atomics is strictly single-threaded; RefCell enforces aliasing"
)]
mod single_threaded {
	use std::cell::Ref;
	use std::cell::RefCell;
	use std::cell::RefMut;
	use std::fmt;

	/// A mutual exclusion lock with `parking_lot`'s API on single-threaded
	/// WebAssembly: backed by [`RefCell`] with zero atomic or poisoning
	/// overhead.
	pub struct Mutex<T: ?Sized>(RefCell<T>);

	// SAFETY: Compiled only on `wasm32` without `target_feature = "atomics"`,
	// where execution is strictly single-threaded and no other thread can
	// observe or race on the inner value. `RefCell` dynamically enforces
	// Rust's aliasing rules on the sole thread.
	unsafe impl<T: ?Sized + Send> Send for Mutex<T> {}
	// SAFETY: Same single-threaded `wasm32` invariant as `Send` above.
	unsafe impl<T: ?Sized + Send> Sync for Mutex<T> {}

	impl<T: Default> Default for Mutex<T> {
		#[inline]
		fn default() -> Self {
			Self::new(T::default())
		}
	}

	impl<T> Mutex<T> {
		/// Creates a new unlocked mutex wrapping `value`.
		#[inline]
		pub const fn new(value: T) -> Self {
			Self(RefCell::new(value))
		}

		/// Consumes this mutex, returning the underlying data.
		#[inline]
		pub fn into_inner(self) -> T {
			self.0.into_inner()
		}
	}

	impl<T: ?Sized> Mutex<T> {
		/// Acquires exclusive mutable access to the inner value.
		#[inline]
		pub fn lock(&self) -> RefMut<'_, T> {
			self.0.borrow_mut()
		}

		/// Attempts to acquire exclusive access without panicking if already
		/// borrowed.
		#[inline]
		pub fn try_lock(&self) -> Option<RefMut<'_, T>> {
			self.0.try_borrow_mut().ok()
		}

		/// Returns a mutable reference to the underlying data.
		#[inline]
		pub fn get_mut(&mut self) -> &mut T {
			self.0.get_mut()
		}
	}

	impl<T: ?Sized + fmt::Debug> fmt::Debug for Mutex<T> {
		fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
			fmt::Debug::fmt(&self.0, f)
		}
	}

	/// A reader-writer lock with `parking_lot`'s API on single-threaded
	/// WebAssembly: backed by [`RefCell`] with zero atomic or poisoning
	/// overhead.
	pub struct RwLock<T: ?Sized>(RefCell<T>);

	// SAFETY: Compiled only on `wasm32` without `target_feature = "atomics"`,
	// where execution is strictly single-threaded. `RefCell` dynamically
	// enforces Rust's aliasing rules on the sole thread.
	unsafe impl<T: ?Sized + Send> Send for RwLock<T> {}
	// SAFETY: Same single-threaded `wasm32` invariant as `Send` above.
	unsafe impl<T: ?Sized + Send + Sync> Sync for RwLock<T> {}

	impl<T: Default> Default for RwLock<T> {
		#[inline]
		fn default() -> Self {
			Self::new(T::default())
		}
	}

	impl<T> RwLock<T> {
		/// Creates a new reader-writer lock wrapping `value`.
		#[inline]
		pub const fn new(value: T) -> Self {
			Self(RefCell::new(value))
		}

		/// Consumes this lock, returning the underlying data.
		#[inline]
		pub fn into_inner(self) -> T {
			self.0.into_inner()
		}
	}

	impl<T: ?Sized> RwLock<T> {
		/// Acquires shared read access to the inner value.
		#[inline]
		pub fn read(&self) -> Ref<'_, T> {
			self.0.borrow()
		}

		/// A read lock that may be taken while this thread already holds one.
		/// `RefCell::borrow` permits arbitrary nested shared borrows.
		#[inline]
		pub fn read_recursive(&self) -> Ref<'_, T> {
			self.0.borrow()
		}

		/// Attempts to acquire shared read access without panicking.
		#[inline]
		pub fn try_read(&self) -> Option<Ref<'_, T>> {
			self.0.try_borrow().ok()
		}

		/// Acquires exclusive write access to the inner value.
		#[inline]
		pub fn write(&self) -> RefMut<'_, T> {
			self.0.borrow_mut()
		}

		/// Attempts to acquire exclusive write access without panicking.
		#[inline]
		pub fn try_write(&self) -> Option<RefMut<'_, T>> {
			self.0.try_borrow_mut().ok()
		}

		/// Returns a mutable reference to the underlying data.
		#[inline]
		pub fn get_mut(&mut self) -> &mut T {
			self.0.get_mut()
		}
	}

	impl<T: ?Sized + fmt::Debug> fmt::Debug for RwLock<T> {
		fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
			fmt::Debug::fmt(&self.0, f)
		}
	}
}
