//! Reactive [`SuspenseContext`], [`Suspense`], and [`ErrorBoundary`] primitives
//! backed directly by `leptoskit_reactive`.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering;
use std::task::Context;
use std::task::Poll;
use std::task::Waker;

use leptoskit_native::Element;
use leptoskit_reactive::ArcRwSignal;
use leptoskit_reactive::Get as _;
use leptoskit_reactive::Owner;
use leptoskit_reactive::Set as _;
use leptoskit_reactive::provide_context;
use leptoskit_reactive::use_context;
use parking_lot::Mutex;

use crate::html::HtmlNode;

struct SuspenseInner {
	pending_atomic: AtomicUsize,
	pending_signal: ArcRwSignal<usize>,
	waiters: Mutex<Vec<Waker>>,
}

/// Tracks in-flight asynchronous resources inside a [`Suspense`] boundary or
/// SSR request.
///
/// Each pending work item acquires a [`SuspenseGuard`] via
/// [`SuspenseContext::increment`]; dropping the guard decrements the counter,
/// updates reactive readers, and wakes any async SSR driver awaiting
/// [`SuspenseContext::wait_all`].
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
	shared_task: Option<(Arc<dyn leptoskit_reactive::SharedContext>, u64)>,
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

/// Renders `children`, falling back to `fallback` whenever the enclosing
/// [`SuspenseContext`] has pending async work.
#[must_use]
pub fn suspense(
	fallback: impl FnOnce() -> HtmlNode,
	children: impl FnOnce() -> HtmlNode,
) -> HtmlNode {
	let rendered = children();
	if let Some(ctx) = SuspenseContext::current()
		&& ctx.pending() > 0
	{
		return fallback();
	}
	rendered
}

/// Renders an [`Element`] subtree, falling back to `fallback` whenever the
/// enclosing [`SuspenseContext`] has pending async work.
#[must_use]
pub fn suspense_element(
	fallback: impl FnOnce() -> Element,
	children: impl FnOnce() -> Element,
) -> Element {
	let rendered = children();
	if let Some(ctx) = SuspenseContext::current()
		&& ctx.pending() > 0
	{
		return fallback();
	}
	rendered
}

/// Renders `body` and intercepts `Err(e)` values with `fallback`.
#[must_use]
pub fn error_boundary<E>(
	body: impl FnOnce() -> Result<HtmlNode, E>,
	fallback: impl FnOnce(E) -> HtmlNode,
) -> HtmlNode {
	match body() {
		Ok(node) => node,
		Err(err) => fallback(err),
	}
}

/// Renders `body` inside `std::panic::catch_unwind` and turns panics into a
/// fallback view (on platforms with unwind support).
#[must_use]
pub fn error_boundary_catching(
	body: impl FnOnce() -> HtmlNode + std::panic::UnwindSafe,
	fallback: impl FnOnce(String) -> HtmlNode,
) -> HtmlNode {
	match std::panic::catch_unwind(body) {
		Ok(node) => node,
		Err(payload) => {
			let message = if let Some(s) = payload.downcast_ref::<&str>() {
				(*s).to_owned()
			} else if let Some(s) = payload.downcast_ref::<String>() {
				s.clone()
			} else {
				"unexpected panic inside ErrorBoundary".to_owned()
			};
			fallback(message)
		}
	}
}
