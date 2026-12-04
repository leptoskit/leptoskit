//! Unified fallible Wasm code-splitting helpers.
//!
//! Works seamlessly with `#[leptoskit_macros::lazy]` and `wasm_split_helpers`
//! without panicking on transient network failures: callers receive a typed
//! [`SplitLoaderError`] they can surface in an [`ErrorBoundary`](crate::suspense::error_boundary).

use std::fmt;
use std::future::Future;

/// Error returned when a lazily split Wasm chunk fails to download, instantiate,
/// or initialize.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SplitLoaderError {
	/// Logical split chunk name.
	pub chunk: String,
	/// Human-readable error detail (network failure, MIME mismatch, etc.).
	pub message: String,
}

impl SplitLoaderError {
	/// Creates a new [`SplitLoaderError`] for `chunk`.
	#[must_use]
	pub fn new(chunk: impl Into<String>, message: impl Into<String>) -> Self {
		Self {
			chunk: chunk.into(),
			message: message.into(),
		}
	}
}

impl fmt::Display for SplitLoaderError {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		write!(
			f,
			"failed to load split chunk `{}`: {}",
			self.chunk, self.message
		)
	}
}

impl std::error::Error for SplitLoaderError {}

/// Current loading state of a split-loaded view or resource.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SplitState<T> {
	/// Chunk load is still in flight.
	Loading,
	/// Chunk loaded and produced `T`.
	Ready(T),
	/// Chunk load failed with [`SplitLoaderError`].
	Failed(SplitLoaderError),
}

impl<T> SplitState<T> {
	/// Whether the split value is ready.
	#[must_use]
	pub const fn is_ready(&self) -> bool {
		matches!(self, Self::Ready(_))
	}

	/// Borrows the ready value, if loaded.
	#[must_use]
	pub const fn as_ready(&self) -> Option<&T> {
		match self {
			Self::Ready(value) => Some(value),
			Self::Loading | Self::Failed(_) => None,
		}
	}

	/// Borrows the error, if loading failed.
	#[must_use]
	pub const fn as_error(&self) -> Option<&SplitLoaderError> {
		match self {
			Self::Failed(err) => Some(err),
			Self::Loading | Self::Ready(_) => None,
		}
	}
}

/// Executes an async split loader, converting any error string into a typed
/// [`SplitLoaderError`] while holding a [`SuspenseGuard`](crate::suspense::SuspenseGuard)
/// if a [`SuspenseContext`](crate::suspense::SuspenseContext) is active.
pub async fn load_split<T, E, Fut>(chunk: &str, loader: Fut) -> Result<T, SplitLoaderError>
where
	E: fmt::Display,
	Fut: Future<Output = Result<T, E>>,
{
	let _guard = crate::suspense::SuspenseContext::current().map(|ctx| ctx.increment());
	loader
		.await
		.map_err(|err| SplitLoaderError::new(chunk, err.to_string()))
}
