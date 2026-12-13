//! Target-neutral async executor and owner-scoped futures, replacing
//! `any_spawner`.
//!
//! - On servers, enable feature `tokio` and call [`Executor::init_tokio`].
//! - In browsers, enable feature `wasm-bindgen` and call
//!   [`Executor::init_wasm_bindgen`].
//! - In native Wasm guests (or custom test harnesses), register a
//!   [`CustomExecutor`] with [`Executor::init_local_custom_executor`] — zero
//!   `wasm-bindgen` glue required.

use std::cell::RefCell;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::task::Context;
use std::task::Poll;

use crate::graph;
use crate::owner::Owner;
use crate::sync::RwLock;

/// A boxed `Send` future spawned on a multi-threaded executor.
pub type PinnedFuture<T = ()> = Pin<Box<dyn Future<Output = T> + Send + 'static>>;

/// A boxed `!Send` future spawned on the current thread's local executor.
pub type PinnedLocalFuture<T = ()> = Pin<Box<dyn Future<Output = T> + 'static>>;

/// Custom runtime executor contract for spawning async tasks.
pub trait CustomExecutor: Send + Sync + 'static {
	/// Spawns a `Send` future.
	fn spawn(&self, fut: PinnedFuture<()>);

	/// Spawns a local (`!Send`) future on the current thread.
	fn spawn_local(&self, fut: PinnedLocalFuture<()>);
}

/// Custom single-threaded executor for local-only runtimes (such as native Wasm
/// guests).
pub trait LocalCustomExecutor: 'static {
	/// Spawns a local (`!Send`) future on the current thread.
	fn spawn_local(&self, fut: PinnedLocalFuture<()>);
}

static GLOBAL_EXECUTOR: RwLock<Option<Arc<dyn CustomExecutor>>> = RwLock::new(None);

thread_local! {
	static LOCAL_EXECUTOR: RefCell<Option<Box<dyn LocalCustomExecutor>>> =
		const { RefCell::new(None) };
}

/// Global/thread-local async task dispatcher.
pub struct Executor;

impl Executor {
	/// Installs a process-wide [`CustomExecutor`].
	pub fn init_custom_executor(executor: impl CustomExecutor) {
		*GLOBAL_EXECUTOR.write() = Some(Arc::new(executor));
	}

	/// Installs a thread-local [`LocalCustomExecutor`] (ideal for
	/// single-threaded Wasm guests).
	pub fn init_local_custom_executor(executor: impl LocalCustomExecutor) {
		LOCAL_EXECUTOR.with_borrow_mut(|slot| *slot = Some(Box::new(executor)));
	}

	/// Installs a thread-local [`LocalCustomExecutor`] only when none is
	/// currently installed on this thread.
	///
	/// Returns `true` when `executor` was installed, or `false` when an
	/// existing local executor was left in place. Framework defaults such as
	/// the native guest runtime's built-in pool use this so they do not
	/// replace a custom executor installed by the application.
	pub fn try_init_local_custom_executor(executor: impl LocalCustomExecutor) -> bool {
		LOCAL_EXECUTOR.with_borrow_mut(|slot| {
			if slot.is_some() {
				return false;
			}
			*slot = Some(Box::new(executor));
			true
		})
	}

	/// Clears the thread-local executor (useful in tests).
	pub fn clear_local_executor() {
		LOCAL_EXECUTOR.with_borrow_mut(|slot| *slot = None);
	}

	/// Configures the executor to spawn onto the current Tokio runtime.
	#[cfg(feature = "tokio")]
	pub fn init_tokio() {
		struct TokioExecutor;

		impl CustomExecutor for TokioExecutor {
			fn spawn(&self, fut: PinnedFuture<()>) {
				tokio::spawn(fut);
			}

			fn spawn_local(&self, fut: PinnedLocalFuture<()>) {
				tokio::task::spawn_local(fut);
			}
		}

		Self::init_custom_executor(TokioExecutor);
	}

	/// Configures the executor to spawn onto
	/// `wasm_bindgen_futures::spawn_local`.
	#[cfg(all(feature = "wasm-bindgen", target_arch = "wasm32"))]
	pub fn init_wasm_bindgen() {
		Self::init_local_custom_executor(WasmBindgenExecutor);
	}

	/// Configures the executor to spawn onto
	/// `wasm_bindgen_futures::spawn_local` only when no local executor is
	/// installed on this thread yet.
	///
	/// Returns `true` when the browser executor was installed, or `false` when
	/// an existing local executor was left in place.
	#[cfg(all(feature = "wasm-bindgen", target_arch = "wasm32"))]
	pub fn try_init_wasm_bindgen() -> bool {
		Self::try_init_local_custom_executor(WasmBindgenExecutor)
	}
}

#[cfg(all(feature = "wasm-bindgen", target_arch = "wasm32"))]
struct WasmBindgenExecutor;

#[cfg(all(feature = "wasm-bindgen", target_arch = "wasm32"))]
impl LocalCustomExecutor for WasmBindgenExecutor {
	fn spawn_local(&self, fut: PinnedLocalFuture<()>) {
		wasm_bindgen_futures::spawn_local(fut);
	}
}

impl Executor {
	/// Spawns a `Send` future onto the configured executor.
	///
	/// # Panics
	///
	/// Panics if no executor has been initialized on this thread or process.
	pub fn spawn(fut: impl Future<Output = ()> + Send + 'static) {
		if let Some(exec) = GLOBAL_EXECUTOR.read().clone() {
			exec.spawn(Box::pin(fut));

			return;
		}

		let mut fut = Some(fut);
		let spawned_locally = LOCAL_EXECUTOR.with_borrow(|slot| {
			if let Some(exec) = slot.as_ref()
				&& let Some(fut) = fut.take()
			{
				exec.spawn_local(Box::pin(fut));
				true
			} else {
				false
			}
		});

		if spawned_locally {
			return;
		}

		#[cfg(feature = "tokio")]
		if let Ok(handle) = tokio::runtime::Handle::try_current()
			&& let Some(fut) = fut.take()
		{
			handle.spawn(fut);

			return;
		}

		#[cfg(all(feature = "wasm-bindgen", target_arch = "wasm32"))]
		if let Some(fut) = fut.take() {
			wasm_bindgen_futures::spawn_local(fut);

			return;
		}

		let _ = fut;
		#[cfg(not(all(feature = "wasm-bindgen", target_arch = "wasm32")))]
		panic!(
			"no leptoskit_reactive executor initialized; call Executor::init_tokio(), \
			 Executor::init_wasm_bindgen(), or Executor::init_local_custom_executor()"
		);
	}

	/// Spawns a `!Send` future onto the thread-local (or global) executor.
	///
	/// # Panics
	///
	/// Panics if no executor has been initialized.
	pub fn spawn_local(fut: impl Future<Output = ()> + 'static) {
		let mut fut = Some(fut);
		let spawned = LOCAL_EXECUTOR.with_borrow(|slot| {
			if let Some(exec) = slot.as_ref()
				&& let Some(fut) = fut.take()
			{
				exec.spawn_local(Box::pin(fut));
				true
			} else {
				false
			}
		});

		if spawned {
			return;
		}

		if let Some(exec) = GLOBAL_EXECUTOR.read().clone()
			&& let Some(fut) = fut.take()
		{
			exec.spawn_local(Box::pin(fut));

			return;
		}

		#[cfg(all(feature = "wasm-bindgen", target_arch = "wasm32"))]
		if let Some(fut) = fut.take() {
			wasm_bindgen_futures::spawn_local(fut);

			return;
		}

		let _ = fut;
		#[cfg(not(all(feature = "wasm-bindgen", target_arch = "wasm32")))]
		panic!(
			"no leptoskit_reactive local executor initialized; call \
			 Executor::init_local_custom_executor(), Executor::init_tokio(), or \
			 Executor::init_wasm_bindgen()"
		);
	}

	/// Yields once to the async runtime, allowing queued tasks and effects to
	/// settle.
	pub async fn tick() {
		struct YieldOnce(bool);

		impl Future for YieldOnce {
			type Output = ();

			fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
				if self.0 {
					Poll::Ready(())
				} else {
					self.0 = true;
					cx.waker().wake_by_ref();
					Poll::Pending
				}
			}
		}

		YieldOnce(false).await;
	}
}

/// Spawns a `Send` future onto the configured [`Executor`], preserving the
/// current [`Owner`] across `.await` points.
pub fn spawn(fut: impl Future<Output = ()> + Send + 'static) {
	Executor::spawn(ScopedFuture::new(fut));
}

/// Spawns a `!Send` future onto the configured [`Executor`], preserving the
/// current [`Owner`] across `.await` points.
pub fn spawn_local(fut: impl Future<Output = ()> + 'static) {
	Executor::spawn_local(ScopedFuture::new(fut));
}

/// Yields once to the async runtime (convenience alias for [`Executor::tick`]).
pub async fn tick() {
	Executor::tick().await;
}

/// Wraps a future so that every `poll` restores the [`Owner`] that was active
/// when the future was created.
pub struct ScopedFuture<F> {
	owner: Option<Owner>,
	untracked: bool,
	inner: Pin<Box<F>>,
}

impl<F: Future> ScopedFuture<F> {
	/// Captures the current [`Owner`] and restores it on every poll.
	#[must_use]
	pub fn new(future: F) -> Self {
		Self {
			owner: Owner::current(),
			untracked: false,
			inner: Box::pin(future),
		}
	}

	/// Captures the current [`Owner`] and polls without any active reactive
	/// observer.
	#[must_use]
	pub fn new_untracked(future: F) -> Self {
		Self {
			owner: Owner::current(),
			untracked: true,
			inner: Box::pin(future),
		}
	}
}

impl<F: Future> Future for ScopedFuture<F> {
	type Output = F::Output;

	fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
		let owner = self.owner.clone();
		let untracked = self.untracked;
		let mut poll_inner = || self.inner.as_mut().poll(cx);
		let mut run = || {
			if untracked {
				graph::untrack(&mut poll_inner)
			} else {
				poll_inner()
			}
		};

		match owner {
			Some(owner) => owner.with(run),
			None => run(),
		}
	}
}
