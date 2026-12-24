//! Reactive [`SuspenseContext`] and [`SuspenseGuard`] primitives for tracking
//! in-flight asynchronous work across SSR, queries, and UI suspense boundaries.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering;
use std::task::Context;
use std::task::Poll;
use std::task::Waker;

use crate::sync::Mutex;

use crate::ArcRwSignal;
use crate::Get as _;
use crate::Owner;
use crate::Set as _;
use crate::SharedContext;
use crate::provide_context;
use crate::use_context;

struct SuspenseInner {
	pending_atomic: AtomicUsize,
	pending_signal: ArcRwSignal<usize>,
	waiters: Mutex<Vec<Waker>>,
}

/// Tracks in-flight asynchronous resources inside a suspense boundary or SSR
/// request.
///
/// Each pending work item acquires a [`SuspenseGuard`] via
/// [`SuspenseContext::increment`] (or [`SuspenseContext::task_id`]); dropping
/// the guard decrements the counter, updates reactive readers, and wakes any
/// async driver awaiting [`SuspenseContext::wait_all`].
#[derive(Clone)]
pub struct SuspenseContext {
	inner: Arc<SuspenseInner>,
}

impl Default for SuspenseContext {
	fn default() -> Self {
		Self::new()
	}
}

impl std::fmt::Debug for SuspenseContext {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.debug_struct("SuspenseContext")
			.field("pending", &self.pending_untracked())
			.finish()
	}
}

impl SuspenseContext {
	/// Creates a new [`SuspenseContext`] with zero pending tasks.
	#[must_use]
	pub fn new() -> Self {
		Self {
			inner: Arc::new(SuspenseInner {
				pending_atomic: AtomicUsize::new(0),
				pending_signal: ArcRwSignal::new(0),
				waiters: Mutex::new(Vec::new()),
			}),
		}
	}

	/// Creates and provides a [`SuspenseContext`] on the current reactive owner.
	#[must_use]
	pub fn provide() -> Self {
		let ctx = Self::new();
		provide_context(ctx.clone());
		ctx
	}

	/// Returns the active [`SuspenseContext`] from the current owner hierarchy.
	#[must_use]
	pub fn current() -> Option<Self> {
		use_context::<Self>()
	}

	/// Increments the pending counter and returns an RAII [`SuspenseGuard`]
	/// that decrements it on drop.
	#[must_use]
	pub fn increment(&self) -> SuspenseGuard {
		let next = self.inner.pending_atomic.fetch_add(1, Ordering::AcqRel) + 1;
		self.inner.pending_signal.set(next);

		let shared_task = Owner::current_shared_context().map(|shared| {
			let id = shared.register_async_task();
			(shared, id)
		});

		SuspenseGuard {
			inner: Arc::clone(&self.inner),
			shared_task,
		}
	}

	/// Alias for [`Self::increment`], returning an RAII guard that keeps this
	/// suspense boundary pending until dropped.
	#[must_use]
	pub fn task_id(&self) -> SuspenseGuard {
		self.increment()
	}

	/// Returns the number of pending tasks and subscribes the current reactive
	/// observer.
	#[must_use]
	pub fn pending(&self) -> usize {
		self.inner.pending_signal.get()
	}

	/// Returns the number of pending tasks without subscribing any observer.
	#[must_use]
	pub fn pending_untracked(&self) -> usize {
		self.inner.pending_atomic.load(Ordering::Acquire)
	}

	/// Returns whether any tasks are currently pending (untracked).
	#[must_use]
	pub fn has_pending(&self) -> bool {
		self.pending_untracked() > 0
	}

	/// Resolves once all currently tracked tasks have completed (`pending == 0`).
	pub async fn wait_all(&self) {
		WaitAll {
			inner: Arc::clone(&self.inner),
		}
		.await;
	}
}

/// RAII handle representing one in-flight suspended resource.
pub struct SuspenseGuard {
	inner: Arc<SuspenseInner>,
	shared_task: Option<(Arc<dyn SharedContext>, u64)>,
}

impl Drop for SuspenseGuard {
	fn drop(&mut self) {
		let prev = self.inner.pending_atomic.fetch_sub(1, Ordering::AcqRel);
		let next = prev.saturating_sub(1);
		self.inner.pending_signal.set(next);

		if let Some((shared, id)) = self.shared_task.take() {
			shared.complete_async_task(id);
		}

		if next == 0 {
			let waiters = std::mem::take(&mut *self.inner.waiters.lock());

			for waker in waiters {
				waker.wake();
			}
		}
	}
}

struct WaitAll {
	inner: Arc<SuspenseInner>,
}

impl Future for WaitAll {
	type Output = ();

	fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
		if self.inner.pending_atomic.load(Ordering::Acquire) == 0 {
			return Poll::Ready(());
		}

		let mut waiters = self.inner.waiters.lock();

		if self.inner.pending_atomic.load(Ordering::Acquire) == 0 {
			return Poll::Ready(());
		}

		if !waiters.iter().any(|w| w.will_wake(cx.waker())) {
			waiters.push(cx.waker().clone());
		}

		Poll::Pending
	}
}
