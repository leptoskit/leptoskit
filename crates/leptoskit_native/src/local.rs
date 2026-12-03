//! State the interface thread keeps, without `thread_local!`'s indirection
//! where a module has one thread.
//!
//! On `wasm32-unknown-unknown`, `thread_local!` reaches its value by calling
//! a function through a pointer on every access. The native guest's
//! interpreter runs that as an indirect call, and inlining cannot remove it
//! unless the key's initializer happens to share a codegen unit with the
//! access: a memoized row's lookup cost more to find the map than to probe
//! it. A wasm module built without the `atomics` feature has no shared memory,
//! so it runs on one thread, and there [`local!`] keeps the value in a plain
//! static with the same `with_borrow` and `with_borrow_mut` methods.
//! Everywhere else it declares a `thread_local!` as before.

#[cfg(all(target_family = "wasm", not(target_feature = "atomics")))]
use std::cell::RefCell;

/// Declares a static the interface thread keeps, as `thread_local!` with a
/// `const` initializer does.
macro_rules! local {
	($(#[$attr:meta])* static $name:ident: $ty:ty = $init:expr;) => {
		#[cfg(all(target_family = "wasm", not(target_feature = "atomics")))]
		$(#[$attr])*
		static $name: $crate::local::Local<$ty> = $crate::local::Local::new($init);

		#[cfg(not(all(target_family = "wasm", not(target_feature = "atomics"))))]
		::std::thread_local! {
			$(#[$attr])*
			static $name: $ty = const { $init };
		}
	};
}

pub(crate) use local;

/// A value in a static of a module with one thread.
#[cfg(all(target_family = "wasm", not(target_feature = "atomics")))]
pub(crate) struct Local<T>(T);

// SAFETY: a wasm module built without the `atomics` feature has no shared
// memory, so no second thread can run its code: a reference to the value
// never reaches another thread.
#[cfg(all(target_family = "wasm", not(target_feature = "atomics")))]
#[expect(
	unsafe_code,
	reason = "a module with one thread shares nothing between threads"
)]
unsafe impl<T> Sync for Local<T> {}

#[cfg(all(target_family = "wasm", not(target_feature = "atomics")))]
impl<T> Local<T> {
	pub(crate) const fn new(value: T) -> Self {
		Self(value)
	}
}

#[cfg(all(target_family = "wasm", not(target_feature = "atomics")))]
impl<T> Local<RefCell<T>> {
	/// Calls `f` with the value borrowed, as `LocalKey::with_borrow` does.
	#[inline]
	pub(crate) fn with_borrow<R>(&'static self, f: impl FnOnce(&T) -> R) -> R {
		f(&self.0.borrow())
	}

	/// Calls `f` with the value borrowed mutably, as
	/// `LocalKey::with_borrow_mut` does.
	#[inline]
	pub(crate) fn with_borrow_mut<R>(&'static self, f: impl FnOnce(&mut T) -> R) -> R {
		f(&mut self.0.borrow_mut())
	}
}
