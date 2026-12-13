//! Core reactive traits for reading, writing, tracking, notifying, and
//! disposing nodes.

use core::panic::Location;

/// Subscribes the currently active reactive observer to this node.
pub trait Track {
	/// Registers the active observer (if any) as a subscriber of `self`.
	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn track(&self);
}

/// Notifies all subscribers of this node that its value may have changed.
pub trait Notify {
	/// Marks subscribers dirty/check and schedules any subscribed effects.
	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn notify(&self);
}

/// Reads a reactive value by reference without subscribing the active observer.
pub trait WithUntracked {
	/// The stored value type.
	type Value;

	/// Borrows the value without tracking, returning `None` if disposed.
	fn try_with_untracked<U>(&self, fun: impl FnOnce(&Self::Value) -> U) -> Option<U>;

	/// Borrows the value without tracking, panicking with causal provenance if
	/// disposed.
	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn with_untracked<U>(&self, fun: impl FnOnce(&Self::Value) -> U) -> U;
}

/// Reads a reactive value by reference, subscribing the active observer.
pub trait With {
	/// The stored value type.
	type Value;

	/// Borrows the value and tracks the read, returning `None` if disposed.
	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn try_with<U>(&self, fun: impl FnOnce(&Self::Value) -> U) -> Option<U>;

	/// Borrows the value and tracks the read, panicking with causal provenance
	/// if disposed.
	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn with<U>(&self, fun: impl FnOnce(&Self::Value) -> U) -> U;
}

/// Clones a reactive value without subscribing the active observer.
pub trait GetUntracked {
	/// The stored value type.
	type Value: Clone;

	/// Clones the value without tracking, returning `None` if disposed.
	fn try_get_untracked(&self) -> Option<Self::Value>;

	/// Clones the value without tracking, panicking with causal provenance if
	/// disposed.
	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn get_untracked(&self) -> Self::Value;
}

/// Clones a reactive value, subscribing the active observer.
pub trait Get {
	/// The stored value type.
	type Value: Clone;

	/// Clones the value and tracks the read, returning `None` if disposed.
	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn try_get(&self) -> Option<Self::Value>;

	/// Clones the value and tracks the read, panicking with causal provenance
	/// if disposed.
	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn get(&self) -> Self::Value;
}

/// Replaces a reactive value and notifies subscribers.
pub trait Set {
	/// The stored value type.
	type Value;

	/// Replaces the value and notifies subscribers. Silently drops `value` if
	/// disposed.
	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn set(&self, value: Self::Value);

	/// Replaces the value if alive, returning `Some(value)` back if already
	/// disposed.
	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn try_set(&self, value: Self::Value) -> Option<Self::Value>;
}

/// Mutates a reactive value in place and notifies subscribers.
pub trait Update {
	/// The stored value type.
	type Value;

	/// Mutates the value in place and notifies subscribers.
	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn update(&self, fun: impl FnOnce(&mut Self::Value));

	/// Mutates the value in place, returning `None` if disposed.
	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn try_update<U>(&self, fun: impl FnOnce(&mut Self::Value) -> U) -> Option<U>;

	/// Mutates the value in place and notifies subscribers only when `fun`
	/// returns `true`.
	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn maybe_update(&self, fun: impl FnOnce(&mut Self::Value) -> bool) -> bool;
}

/// Mutates a reactive value in place without notifying subscribers.
pub trait UpdateUntracked: Update {
	/// Mutates the value in place without notifying subscribers.
	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn update_untracked(&self, fun: impl FnOnce(&mut Self::Value)) {
		let _ = self.maybe_update(|value| {
			fun(value);
			false
		});
	}

	/// Mutates the value in place without notifying subscribers, returning
	/// `None` if disposed.
	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn try_update_untracked<U>(&self, fun: impl FnOnce(&mut Self::Value) -> U) -> Option<U> {
		let mut out = None;
		let _ = self.maybe_update(|value| {
			out = Some(fun(value));
			false
		});
		out
	}
}

impl<T: Update + ?Sized> UpdateUntracked for T {}

/// Explicitly disposes an arena-owned reactive handle.
pub trait Dispose {
	/// Disposes this node and drops its stored value.
	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn dispose(self);

	/// Whether this node has already been disposed.
	fn is_disposed(&self) -> bool;
}

/// Non-reactive value read by reference (for [`crate::StoredValue`]).
pub trait WithValue {
	/// The stored value type.
	type Value;

	/// Borrows the stored value, returning `None` if disposed.
	fn try_with_value<U>(&self, fun: impl FnOnce(&Self::Value) -> U) -> Option<U>;

	/// Borrows the stored value, panicking with causal provenance if disposed.
	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn with_value<U>(&self, fun: impl FnOnce(&Self::Value) -> U) -> U;
}

/// Non-reactive cloned value read (for [`crate::StoredValue`]).
pub trait GetValue {
	/// The stored value type.
	type Value: Clone;

	/// Clones the stored value, returning `None` if disposed.
	fn try_get_value(&self) -> Option<Self::Value>;

	/// Clones the stored value, panicking with causal provenance if disposed.
	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn get_value(&self) -> Self::Value;
}

/// Non-reactive value replacement (for [`crate::StoredValue`]).
pub trait SetValue {
	/// The stored value type.
	type Value;

	/// Replaces the stored value.
	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn set_value(&self, value: Self::Value);

	/// Replaces the stored value, returning `Some(value)` if already disposed.
	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn try_set_value(&self, value: Self::Value) -> Option<Self::Value>;
}

/// Non-reactive in-place mutation (for [`crate::StoredValue`]).
pub trait UpdateValue {
	/// The stored value type.
	type Value;

	/// Mutates the stored value in place.
	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn update_value(&self, fun: impl FnOnce(&mut Self::Value));

	/// Mutates the stored value in place, returning `None` if disposed.
	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn try_update_value<U>(&self, fun: impl FnOnce(&mut Self::Value) -> U) -> Option<U>;
}

/// Exposes the source location where a reactive node or owner was created.
pub trait DefinedAt {
	/// Source location captured when the `diagnostics` feature is enabled.
	fn defined_at(&self) -> Option<&'static Location<'static>>;
}
