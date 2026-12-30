//! Subscriber lists and spawning, shared by the caches and managers.

use std::future::Future;
use std::sync::Arc;
use std::sync::Weak;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering;

use leptoskit_reactive::ScopedFuture;
use parking_lot::Mutex;

type Listener<A> = Arc<dyn Fn(&A) + Send + Sync>;

struct ListenerState<A> {
	entries: Mutex<Vec<(u64, Listener<A>)>>,
	count: AtomicUsize,
}

impl<A> Default for ListenerState<A> {
	fn default() -> Self {
		Self {
			entries: Mutex::new(Vec::new()),
			count: AtomicUsize::new(0),
		}
	}
}

/// A list of callbacks with drop-to-unsubscribe handles.
pub(crate) struct Listeners<A> {
	inner: Arc<ListenerState<A>>,
	next_id: AtomicU64,
}

impl<A> Default for Listeners<A> {
	fn default() -> Self {
		Self {
			inner: Arc::default(),
			next_id: AtomicU64::new(1),
		}
	}
}

impl<A: 'static> Listeners<A> {
	pub(crate) fn subscribe(&self, listener: impl Fn(&A) + Send + Sync + 'static) -> Subscription {
		let id = self.next_id.fetch_add(1, Ordering::Relaxed);
		{
			let mut entries = self.inner.entries.lock();
			entries.push((id, Arc::new(listener)));
			self.inner.count.store(entries.len(), Ordering::Release);
		}
		let inner: Weak<ListenerState<A>> = Arc::downgrade(&self.inner);
		Subscription::new(move || {
			if let Some(inner) = inner.upgrade() {
				let mut entries = inner.entries.lock();
				entries.retain(|(entry, _)| *entry != id);
				inner.count.store(entries.len(), Ordering::Release);
			}
		})
	}

	pub(crate) fn emit(&self, event: &A) {
		if self.is_empty() {
			return;
		}

		// Listeners are cloned out so a callback may subscribe or unsubscribe
		// without deadlocking on the list.
		let listeners: Vec<Listener<A>> = self
			.inner
			.entries
			.lock()
			.iter()
			.map(|(_, listener)| Arc::clone(listener))
			.collect();

		for listener in listeners {
			listener(event);
		}
	}

	pub(crate) fn is_empty(&self) -> bool {
		self.inner.count.load(Ordering::Acquire) == 0
	}
}

/// Keeps a subscription alive; dropping it unsubscribes.
#[must_use = "dropping a subscription unsubscribes it; call `forget` to keep it for the program's \
              lifetime"]
pub struct Subscription {
	unsubscribe: Option<Box<dyn FnOnce() + Send + Sync>>,
}

impl Subscription {
	/// A subscription that runs `unsubscribe` when dropped.
	pub(crate) fn new(unsubscribe: impl FnOnce() + Send + Sync + 'static) -> Self {
		Self {
			unsubscribe: Some(Box::new(unsubscribe)),
		}
	}

	/// Keeps the subscription for the rest of the program.
	pub fn forget(mut self) {
		self.unsubscribe = None;
	}
}

impl Drop for Subscription {
	fn drop(&mut self) {
		if let Some(unsubscribe) = self.unsubscribe.take() {
			unsubscribe();
		}
	}
}

impl std::fmt::Debug for Subscription {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.debug_struct("Subscription")
			.field("active", &self.unsubscribe.is_some())
			.finish()
	}
}

/// Spawns a background task that keeps the current reactive owner, so
/// fetchers can read context, but tracks nothing: whatever effect happens to
/// be running when a fetch starts must not subscribe to signals the fetcher
/// reads.
///
/// `wasm-bindgen` only runs thread-local tasks, so the browser spawns locally
/// while every other target uses the thread-safe executor.
pub(crate) fn spawn(fut: impl Future<Output = ()> + Send + 'static) {
	let fut = ScopedFuture::new_untracked(fut);
	#[cfg(not(target_family = "wasm"))]
	leptoskit_reactive::Executor::spawn(fut);
	#[cfg(target_family = "wasm")]
	leptoskit_reactive::Executor::spawn_local(fut);
}
