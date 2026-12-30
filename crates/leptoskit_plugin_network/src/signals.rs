//! Reactive network state over the plugin's snapshot sources.
//!
//! [`use_network`] publishes the first snapshot, then follows changes until
//! the reactive owner is disposed or a source call fails. The host executor
//! owns the driving future; nothing is spawned internally.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use leptoskit_reactive::ReadSignal;
use leptoskit_reactive::RwSignal;
use leptoskit_reactive::prelude::*;

use crate::Error;
use crate::Snapshot;
use crate::watch::NetworkSource;
use crate::watch::SendNetworkSource;
use crate::watch::SharedSource;
use crate::watch::SleepOutcome;
use crate::watch::SourceFuture;
#[cfg(all(target_arch = "wasm32", target_os = "unknown", not(feature = "guest")))]
pub use crate::watch::WebNetwork;
use crate::watch::observe_changes;

/// The future that keeps a network signal current.
pub type NetworkTask = Pin<Box<dyn Future<Output = Result<(), Error>>>>;

mod private {
	/// Seals [`Source`](super::Source) to this crate's implementations.
	pub trait Sealed {}
}

/// Snapshot sources usable with [`use_network`]: the interpreter's client,
/// the browser API, desktop adapters, and shared multi-observer hubs. Sealed;
/// test doubles live in this crate.
pub trait Source: private::Sealed + Send + Sync + 'static {
	/// Reads the current snapshot.
	fn snapshot(&self) -> SourceFuture<'_, Result<Snapshot, Error>>;
	/// Resolves once the platform differs from `previous`.
	fn wait_for_change(&self, previous: Snapshot) -> SourceFuture<'_, Result<Snapshot, Error>>;
}

#[cfg(all(target_arch = "wasm32", feature = "guest"))]
impl private::Sealed for crate::guest::Network {}

#[cfg(all(target_arch = "wasm32", feature = "guest"))]
impl Source for crate::guest::Network {
	fn snapshot(&self) -> SourceFuture<'_, Result<Snapshot, Error>> {
		let client = *self;
		Box::pin(async move { client.snapshot().await })
	}

	fn wait_for_change(&self, previous: Snapshot) -> SourceFuture<'_, Result<Snapshot, Error>> {
		let client = *self;
		Box::pin(async move { client.wait_for_change(previous).await })
	}
}

#[cfg(all(target_arch = "wasm32", target_os = "unknown", not(feature = "guest")))]
impl private::Sealed for WebNetwork {}

#[cfg(all(target_arch = "wasm32", target_os = "unknown", not(feature = "guest")))]
impl Source for WebNetwork {
	fn snapshot(&self) -> SourceFuture<'_, Result<Snapshot, Error>> {
		Box::pin(std::future::ready(crate::web::snapshot()))
	}

	fn wait_for_change(&self, previous: Snapshot) -> SourceFuture<'_, Result<Snapshot, Error>> {
		Box::pin(crate::web::wait_for_change(previous))
	}
}

#[cfg(any(
	target_os = "macos",
	target_os = "windows",
	all(target_os = "linux", not(target_env = "ohos"))
))]
impl private::Sealed for crate::desktop::Network {}

#[cfg(any(
	target_os = "macos",
	target_os = "windows",
	all(target_os = "linux", not(target_env = "ohos"))
))]
impl Source for crate::desktop::Network {
	fn snapshot(&self) -> SourceFuture<'_, Result<Snapshot, Error>> {
		NetworkSource::snapshot(self)
	}

	fn wait_for_change(&self, previous: Snapshot) -> SourceFuture<'_, Result<Snapshot, Error>> {
		NetworkSource::wait_for_change(self, previous)
	}
}

impl<S: SendNetworkSource> private::Sealed for SharedSource<S> {}

impl<S: SendNetworkSource> Source for SharedSource<S> {
	fn snapshot(&self) -> SourceFuture<'_, Result<Snapshot, Error>> {
		NetworkSource::snapshot(self)
	}

	fn wait_for_change(&self, previous: Snapshot) -> SourceFuture<'_, Result<Snapshot, Error>> {
		NetworkSource::wait_for_change(self, previous)
	}
}

impl<S: Source> private::Sealed for Arc<S> {}

impl<S: Source> Source for Arc<S> {
	fn snapshot(&self) -> SourceFuture<'_, Result<Snapshot, Error>> {
		(**self).snapshot()
	}

	fn wait_for_change(&self, previous: Snapshot) -> SourceFuture<'_, Result<Snapshot, Error>> {
		(**self).wait_for_change(previous)
	}
}

/// Reactive network state.
pub struct UseNetworkReturn {
	/// `None` until the first snapshot resolves; later failures keep the last
	/// published value.
	pub value: ReadSignal<Option<Snapshot>>,
	/// Spawn once on the host executor. Completes with `Ok` when the owner is
	/// disposed, or with the first source error.
	pub task: NetworkTask,
}

/// Publishes network snapshots into a signal inside a Leptos owner.
///
/// The task performs one snapshot, then repeatedly waits for platform
/// changes; each result replaces the signal's value. Owner disposal ends the
/// task cleanly once the in-flight operation resolves, and dropping the task
/// cancels its outstanding wait. Multiple owners can observe `guest::Network`
/// or a [`SharedSource`] concurrently without triggering `Error::Busy`; use
/// [`use_network_with_polling`] when you also want automatic `snapshot()`
/// polling fallback on desktop hosts.
pub fn use_network(source: impl Source) -> UseNetworkReturn {
	let value = RwSignal::new(None);
	let task = Box::pin(async move {
		let mut previous = source.snapshot().await?;
		if value.try_set(Some(previous)).is_some() {
			return Ok(());
		}
		loop {
			if value.is_disposed() {
				return Ok(());
			}

			let next = source.wait_for_change(previous).await?;
			if value.try_set(Some(next)).is_some() {
				return Ok(());
			}

			previous = next;
		}
	});
	UseNetworkReturn {
		value: value.read_only(),
		task,
	}
}

/// Publishes network snapshots into a signal inside a Leptos owner, using
/// [`observe_changes`] for silent unavailable-plugin handling, desktop
/// `snapshot()` polling fallback, and `Error::Busy` backoff.
pub fn use_network_with_polling<S, F, Fut>(
	source: S,
	poll_interval: Duration,
	mut sleep: F,
) -> UseNetworkReturn
where
	S: NetworkSource + 'static,
	F: FnMut(Duration) -> Fut + 'static,
	Fut: Future + 'static,
	Fut::Output: SleepOutcome,
{
	let value = RwSignal::new(None);
	let task = Box::pin(async move {
		observe_changes(
			source,
			poll_interval,
			move |duration| {
				let fut = (!value.is_disposed()).then(|| sleep(duration));
				async move {
					match fut {
						Some(fut) => fut.await.should_continue() && !value.is_disposed(),
						None => false,
					}
				}
			},
			move |snapshot| value.try_set(Some(snapshot)).is_none(),
		)
		.await
	});
	UseNetworkReturn {
		value: value.read_only(),
		task,
	}
}

#[cfg(all(not(target_arch = "wasm32"), test))]
mod tests {
	use std::collections::VecDeque;
	use std::pin::Pin;
	use std::sync::Mutex;
	use std::sync::atomic::AtomicBool;
	use std::sync::atomic::Ordering;
	use std::task::Context;
	use std::task::Poll;
	use std::task::Waker;

	use futures::executor::block_on;
	use futures::task::noop_waker;
	use leptoskit_reactive::Get;
	use leptoskit_reactive::Owner;

	use super::Source;
	use super::use_network;
	use crate::Connection;
	use crate::Error;
	use crate::Snapshot;

	fn online(connected: bool) -> Snapshot {
		Snapshot::connection(Connection::Wifi, Some(connected))
	}

	/// Yields queued results in order; an empty queue reports `Unavailable`.
	struct Fake {
		calls: Mutex<VecDeque<Result<Snapshot, Error>>>,
		delay_first_wait: AtomicBool,
	}

	impl Fake {
		fn new(calls: Vec<Result<Snapshot, Error>>) -> Self {
			Self {
				calls: Mutex::new(calls.into()),
				delay_first_wait: AtomicBool::new(false),
			}
		}

		fn pop(&self) -> Result<Snapshot, Error> {
			self.calls
				.lock()
				.unwrap()
				.pop_front()
				.unwrap_or(Err(Error::Unavailable))
		}
	}

	impl super::private::Sealed for Fake {}

	impl Source for Fake {
		fn snapshot(&self) -> super::SourceFuture<'_, Result<Snapshot, Error>> {
			Box::pin(std::future::ready(self.pop()))
		}

		fn wait_for_change(
			&self,
			_previous: Snapshot,
		) -> super::SourceFuture<'_, Result<Snapshot, Error>> {
			let result = self.pop();
			let delay = self.delay_first_wait.swap(false, Ordering::Relaxed);
			Box::pin(PendingOnce { result, delay })
		}
	}

	/// Pends once when asked, then yields. Lets tests act between polls.
	struct PendingOnce {
		result: Result<Snapshot, Error>,
		delay: bool,
	}

	impl Future for PendingOnce {
		type Output = Result<Snapshot, Error>;

		fn poll(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Self::Output> {
			if self.delay {
				self.delay = false;
				context.waker().wake_by_ref();

				return Poll::Pending;
			}

			Poll::Ready(self.result)
		}
	}

	#[test]
	fn publishes_snapshots_until_the_source_fails() {
		let owner = Owner::new();
		let source = Fake::new(vec![Ok(online(true)), Ok(online(false)), Err(Error::Busy)]);
		let hook = owner.with(|| use_network(source));
		assert_eq!(hook.value.get(), None);
		assert_eq!(block_on(hook.task), Err(Error::Busy));
		assert_eq!(
			hook.value.get().map(|snapshot| snapshot.connected),
			Some(Some(false))
		);
		owner.cleanup();
	}

	#[test]
	fn owner_disposal_during_a_wait_ends_the_task_cleanly() {
		let owner = Owner::new();
		let source = Fake::new(vec![Ok(online(true)), Ok(online(false))]);
		source.delay_first_wait.store(true, Ordering::Relaxed);
		let hook = owner.with(|| use_network(source));
		let mut task = hook.task;
		let waker: Waker = noop_waker();
		let mut context = Context::from_waker(&waker);
		assert!(task.as_mut().poll(&mut context).is_pending());

		owner.cleanup();
		assert_eq!(task.as_mut().poll(&mut context), Poll::Ready(Ok(())));
	}

	#[test]
	fn initial_snapshot_failure_leaves_the_signal_empty() {
		let owner = Owner::new();
		let source = Fake::new(vec![Err(Error::PermissionDenied)]);
		let hook = owner.with(|| use_network(source));
		assert_eq!(block_on(hook.task), Err(Error::PermissionDenied));
		assert_eq!(hook.value.get(), None);
		owner.cleanup();
	}

	impl super::NetworkSource for Fake {
		fn snapshot(&self) -> super::SourceFuture<'_, Result<Snapshot, Error>> {
			Box::pin(std::future::ready(self.pop()))
		}

		fn wait_for_change(
			&self,
			_previous: Snapshot,
		) -> super::SourceFuture<'_, Result<Snapshot, Error>> {
			let result = self.pop();
			let delay = self.delay_first_wait.swap(false, Ordering::Relaxed);
			Box::pin(PendingOnce { result, delay })
		}
	}

	#[test]
	fn use_network_with_polling_falls_back_on_unavailable_and_stops_on_disposal() {
		let owner = Owner::new();
		let source = Fake::new(vec![
			Ok(online(true)),
			Err(Error::Unavailable), // wait_for_change unavailable -> poll mode
			Ok(online(false)),       // polled snapshot updates signal
			Ok(online(false)),       // unchanged poll
		]);
		let mut polls = 0_usize;
		let hook = owner.with(|| {
			super::use_network_with_polling(
				source,
				std::time::Duration::from_millis(10),
				move |_| {
					polls += 1;
					std::future::ready(polls <= 2)
				},
			)
		});

		assert_eq!(block_on(hook.task), Ok(()));
		assert_eq!(
			hook.value.get().map(|snapshot| snapshot.connected),
			Some(Some(false))
		);
		owner.cleanup();
	}

	#[test]
	fn two_use_network_hooks_share_one_shared_source_without_busy() {
		use std::sync::Arc;
		use std::sync::atomic::AtomicUsize;

		use futures::channel::oneshot;

		struct SingleWaiterBackend {
			current: Mutex<Snapshot>,
			active: Arc<AtomicUsize>,
			pending: Mutex<VecDeque<oneshot::Sender<Result<Snapshot, Error>>>>,
		}

		impl super::SendNetworkSource for SingleWaiterBackend {
			fn snapshot(&self) -> crate::SendSourceFuture<'_, Result<Snapshot, Error>> {
				Box::pin(std::future::ready(Ok(*self.current.lock().unwrap())))
			}

			fn wait_for_change(
				&self,
				_previous: Snapshot,
			) -> crate::SendSourceFuture<'_, Result<Snapshot, Error>> {
				if self.active.fetch_add(1, Ordering::AcqRel) > 0 {
					self.active.fetch_sub(1, Ordering::AcqRel);
					return Box::pin(std::future::ready(Err(Error::Busy)));
				}

				let (sender, receiver) = oneshot::channel();
				self.pending.lock().unwrap().push_back(sender);
				let active = Arc::clone(&self.active);
				Box::pin(async move {
					let result = receiver.await.unwrap_or(Err(Error::Cancelled));
					active.fetch_sub(1, Ordering::AcqRel);
					result
				})
			}
		}

		let backend = Arc::new(SingleWaiterBackend {
			current: Mutex::new(online(true)),
			active: Arc::new(AtomicUsize::new(0)),
			pending: Mutex::new(VecDeque::new()),
		});
		let shared = super::SharedSource::new(Arc::clone(&backend));

		let owner_a = Owner::new();
		let owner_b = Owner::new();
		let mut hook_a = owner_a.with(|| use_network(shared.clone()));
		let mut hook_b = owner_b.with(|| use_network(shared.clone()));

		let waker = noop_waker();
		let mut cx = Context::from_waker(&waker);
		assert!(hook_a.task.as_mut().poll(&mut cx).is_pending());
		assert!(hook_b.task.as_mut().poll(&mut cx).is_pending());
		assert_eq!(shared.waiter_count(), 2);
		assert_eq!(backend.active.load(Ordering::Relaxed), 1);

		*backend.current.lock().unwrap() = online(false);
		backend
			.pending
			.lock()
			.unwrap()
			.pop_front()
			.unwrap()
			.send(Ok(online(false)))
			.unwrap();

		assert!(hook_a.task.as_mut().poll(&mut cx).is_pending());
		assert!(hook_b.task.as_mut().poll(&mut cx).is_pending());
		assert_eq!(
			hook_a.value.get().map(|snapshot| snapshot.connected),
			Some(Some(false))
		);
		assert_eq!(
			hook_b.value.get().map(|snapshot| snapshot.connected),
			Some(Some(false))
		);

		owner_a.cleanup();
		owner_b.cleanup();
	}
}
