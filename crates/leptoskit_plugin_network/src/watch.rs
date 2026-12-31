//! Platform-independent network observation and multi-observer multiplexing.
//!
//! [`observe_changes`] drives a [`NetworkSource`] for callers such as reactive
//! hooks or an offline/online manager:
//!
//! - Exits silently when the plugin is unavailable (`Error::Unavailable` on the
//!   initial snapshot).
//! - Streams push transitions from `wait_for_change` whenever the platform
//!   supports them (Apple `NWPathMonitor`, Android `ConnectivityManager`, and
//!   browser events).
//! - Transparently falls back to bounded `snapshot()` polling when
//!   `wait_for_change` returns [`Error::Unavailable`] (desktop adapters) or
//!   backs off on [`Error::Busy`], emitting updates only when the reading
//!   actually changes.
//!
//! [`SharedSource`] multiplexes a single underlying `wait_for_change` future
//! across any number of concurrent observers so platforms that allow only one
//! outstanding change watcher never reject a second observer with
//! [`Error::Busy`].

use std::collections::BTreeMap;
use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::MutexGuard;
use std::sync::PoisonError;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;
use std::task::Context;
use std::task::Poll;
use std::task::Wake;
use std::task::Waker;
use std::time::Duration;

use crate::Error;
use crate::Snapshot;

/// Default interval between fallback `snapshot()` polls on platforms where
/// `WAIT_FOR_CHANGE` is unavailable or temporarily busy.
pub const DEFAULT_POLL_INTERVAL: Duration = Duration::from_secs(5);

/// One source operation, polled by the caller's executor.
pub type SourceFuture<'a, T> = Pin<Box<dyn Future<Output = T> + 'a>>;

/// One `Send` source operation, usable inside [`SharedSource`].
pub type SendSourceFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Snapshot and change-notification source usable with [`observe_changes`].
pub trait NetworkSource {
	/// Reads the current snapshot.
	fn snapshot(&self) -> SourceFuture<'_, Result<Snapshot, Error>>;
	/// Resolves once the platform reports a reading different from `previous`.
	fn wait_for_change(&self, previous: Snapshot) -> SourceFuture<'_, Result<Snapshot, Error>>;
}

/// A `Send + Sync + 'static` snapshot source whose futures are `Send`,
/// suitable for sharing across concurrent observers with [`SharedSource`].
pub trait SendNetworkSource: Send + Sync + 'static {
	/// Reads the current snapshot.
	fn snapshot(&self) -> SendSourceFuture<'_, Result<Snapshot, Error>>;
	/// Resolves once the platform reports a reading different from `previous`.
	fn wait_for_change(&self, previous: Snapshot) -> SendSourceFuture<'_, Result<Snapshot, Error>>;
}

impl<S: NetworkSource + ?Sized> NetworkSource for &S {
	fn snapshot(&self) -> SourceFuture<'_, Result<Snapshot, Error>> {
		(**self).snapshot()
	}

	fn wait_for_change(&self, previous: Snapshot) -> SourceFuture<'_, Result<Snapshot, Error>> {
		(**self).wait_for_change(previous)
	}
}

impl<S: NetworkSource + ?Sized> NetworkSource for Arc<S> {
	fn snapshot(&self) -> SourceFuture<'_, Result<Snapshot, Error>> {
		(**self).snapshot()
	}

	fn wait_for_change(&self, previous: Snapshot) -> SourceFuture<'_, Result<Snapshot, Error>> {
		(**self).wait_for_change(previous)
	}
}

impl<S: SendNetworkSource + ?Sized> SendNetworkSource for Arc<S> {
	fn snapshot(&self) -> SendSourceFuture<'_, Result<Snapshot, Error>> {
		(**self).snapshot()
	}

	fn wait_for_change(&self, previous: Snapshot) -> SendSourceFuture<'_, Result<Snapshot, Error>> {
		(**self).wait_for_change(previous)
	}
}

#[cfg(any(
	target_os = "macos",
	target_os = "windows",
	all(target_os = "linux", not(target_env = "ohos"))
))]
impl NetworkSource for crate::desktop::Network {
	fn snapshot(&self) -> SourceFuture<'_, Result<Snapshot, Error>> {
		Box::pin(std::future::ready(crate::desktop::snapshot()))
	}

	fn wait_for_change(&self, _previous: Snapshot) -> SourceFuture<'_, Result<Snapshot, Error>> {
		Box::pin(std::future::ready(Err(Error::Unavailable)))
	}
}

#[cfg(any(
	target_os = "macos",
	target_os = "windows",
	all(target_os = "linux", not(target_env = "ohos"))
))]
impl SendNetworkSource for crate::desktop::Network {
	fn snapshot(&self) -> SendSourceFuture<'_, Result<Snapshot, Error>> {
		Box::pin(std::future::ready(crate::desktop::snapshot()))
	}

	fn wait_for_change(
		&self,
		_previous: Snapshot,
	) -> SendSourceFuture<'_, Result<Snapshot, Error>> {
		Box::pin(std::future::ready(Err(Error::Unavailable)))
	}
}

#[cfg(all(target_arch = "wasm32", feature = "guest"))]
impl NetworkSource for crate::guest::Network {
	fn snapshot(&self) -> SourceFuture<'_, Result<Snapshot, Error>> {
		let client = *self;
		Box::pin(async move { client.snapshot().await })
	}

	fn wait_for_change(&self, previous: Snapshot) -> SourceFuture<'_, Result<Snapshot, Error>> {
		let client = *self;
		Box::pin(async move { client.wait_for_change(previous).await })
	}
}

#[cfg(all(target_arch = "wasm32", feature = "guest"))]
impl SendNetworkSource for crate::guest::Network {
	fn snapshot(&self) -> SendSourceFuture<'_, Result<Snapshot, Error>> {
		let client = *self;
		Box::pin(async move { client.snapshot().await })
	}

	fn wait_for_change(&self, previous: Snapshot) -> SendSourceFuture<'_, Result<Snapshot, Error>> {
		let client = *self;
		Box::pin(async move { client.wait_for_change(previous).await })
	}
}

/// Browser Network Information API source; unsupported browsers fail with
/// `Unavailable`.
#[cfg(all(target_arch = "wasm32", target_os = "unknown", not(feature = "guest")))]
#[derive(Debug, Clone, Copy)]
pub struct WebNetwork;

#[cfg(all(target_arch = "wasm32", target_os = "unknown", not(feature = "guest")))]
impl NetworkSource for WebNetwork {
	fn snapshot(&self) -> SourceFuture<'_, Result<Snapshot, Error>> {
		Box::pin(std::future::ready(crate::web::snapshot()))
	}

	fn wait_for_change(&self, previous: Snapshot) -> SourceFuture<'_, Result<Snapshot, Error>> {
		Box::pin(crate::web::wait_for_change(previous))
	}
}

/// Result of a sleep/backoff wait in [`observe_changes`].
///
/// Returning `true`, `Ok(_)`, or `()` continues polling; returning `false` or
/// `Err(_)` stops observation cleanly without spinning.
pub trait SleepOutcome {
	/// Whether observation should continue after the sleep finishes.
	fn should_continue(&self) -> bool;
}

impl SleepOutcome for bool {
	fn should_continue(&self) -> bool {
		*self
	}
}

impl<T, E> SleepOutcome for Result<T, E> {
	fn should_continue(&self) -> bool {
		self.is_ok()
	}
}

impl SleepOutcome for () {
	fn should_continue(&self) -> bool {
		true
	}
}

/// Performs one bounded backoff sleep followed by a `snapshot()` check.
/// Returns `Ok(true)` to keep observing, `Ok(false)` to exit cleanly, or an
/// unrecoverable source error.
async fn poll_once<S, F, Fut>(
	source: &S,
	previous: &mut Snapshot,
	poll_interval: Duration,
	sleep: &mut F,
	on_snapshot: &mut impl FnMut(Snapshot) -> bool,
) -> Result<bool, Error>
where
	S: NetworkSource,
	F: FnMut(Duration) -> Fut,
	Fut: Future,
	Fut::Output: SleepOutcome,
{
	if !sleep(poll_interval).await.should_continue() {
		return Ok(false);
	}

	match source.snapshot().await {
		Ok(next) => {
			if next != *previous {
				*previous = next;
				return Ok(on_snapshot(next));
			}

			Ok(true)
		}
		Err(Error::Unavailable) => Ok(false),
		Err(Error::Busy) => Ok(true),
		Err(error) => Err(error),
	}
}

/// Observes network snapshot changes from `source`, calling `on_snapshot` with
/// the initial reading and every subsequent change.
///
/// - If the initial `snapshot()` fails with [`Error::Unavailable`] (for
///   example, when the `network` plugin is not enabled on the host), returns
///   `Ok(())` without looping.
/// - Calls `on_snapshot(initial)` immediately; returning `false` from
///   `on_snapshot` stops observation cleanly.
/// - Waits for push transitions with `wait_for_change(previous)` while the
///   platform supports it.
/// - When `wait_for_change` returns [`Error::Unavailable`] (such as the
///   desktop `desktop::Network` adapter), transparently switches to bounded
///   polling via `sleep(poll_interval)` and `snapshot()`, invoking
///   `on_snapshot` only when the reading changes.
/// - When `wait_for_change` returns [`Error::Busy`], backs off via
///   `sleep(poll_interval)` and polls `snapshot()` instead of failing hard or
///   spinning, then retries push observation on the next iteration.
/// - If `sleep` signals failure or cancellation (`false` or `Err(_)`), exits
///   cleanly with `Ok(())` rather than tight-looping.
pub async fn observe_changes<S, F, Fut>(
	source: S,
	poll_interval: Duration,
	mut sleep: F,
	mut on_snapshot: impl FnMut(Snapshot) -> bool,
) -> Result<(), Error>
where
	S: NetworkSource,
	F: FnMut(Duration) -> Fut,
	Fut: Future,
	Fut::Output: SleepOutcome,
{
	let mut previous = match source.snapshot().await {
		Ok(snapshot) => snapshot,
		Err(Error::Unavailable) => return Ok(()),
		Err(error) => return Err(error),
	};

	if !on_snapshot(previous) {
		return Ok(());
	}

	let mut wait_supported = true;

	loop {
		if !wait_supported {
			if !poll_once(
				&source,
				&mut previous,
				poll_interval,
				&mut sleep,
				&mut on_snapshot,
			)
			.await?
			{
				return Ok(());
			}

			continue;
		}

		match source.wait_for_change(previous).await {
			Ok(next) => {
				if next != previous {
					previous = next;
					if !on_snapshot(next) {
						return Ok(());
					}
				}
			}
			Err(Error::Unavailable) => {
				wait_supported = false;
			}
			Err(Error::Busy) => {
				if !poll_once(
					&source,
					&mut previous,
					poll_interval,
					&mut sleep,
					&mut on_snapshot,
				)
				.await?
				{
					return Ok(());
				}
			}
			Err(error) => return Err(error),
		}
	}
}

/// One registered waiter inside [`SharedSource`].
struct Waiter {
	previous: Snapshot,
	result: Option<Result<Snapshot, Error>>,
}

/// The single active underlying `wait_for_change` future.
struct InFlight {
	baseline: Snapshot,
	future: SendSourceFuture<'static, Result<Snapshot, Error>>,
}

/// Fan-out waker registry kept separate from [`SharedState`] so waking never
/// contends with or deadlocks against state locks during polling.
struct WakerHub {
	woken: AtomicBool,
	wakers: Mutex<BTreeMap<u64, Waker>>,
}

impl WakerHub {
	fn new() -> Self {
		Self {
			woken: AtomicBool::new(false),
			wakers: Mutex::new(BTreeMap::new()),
		}
	}

	fn register(&self, id: u64, waker: &Waker) {
		let mut wakers = self.wakers.lock().unwrap_or_else(PoisonError::into_inner);
		match wakers.get_mut(&id) {
			Some(existing) => existing.clone_from(waker),
			None => {
				wakers.insert(id, waker.clone());
			}
		}
	}

	fn remove(&self, id: u64) {
		let mut wakers = self.wakers.lock().unwrap_or_else(PoisonError::into_inner);
		wakers.remove(&id);
	}

	fn wake_all(&self) {
		let to_wake: Vec<Waker> = {
			let wakers = self.wakers.lock().unwrap_or_else(PoisonError::into_inner);
			wakers.values().cloned().collect()
		};
		for waker in to_wake {
			waker.wake();
		}
	}

	fn wake_all_except(&self, skip_id: u64) {
		let to_wake: Vec<Waker> = {
			let wakers = self.wakers.lock().unwrap_or_else(PoisonError::into_inner);
			wakers
				.iter()
				.filter(|(id, _)| **id != skip_id)
				.map(|(_, waker)| waker.clone())
				.collect()
		};
		for waker in to_wake {
			waker.wake();
		}
	}
}

impl Wake for WakerHub {
	fn wake(self: Arc<Self>) {
		self.wake_by_ref();
	}

	fn wake_by_ref(self: &Arc<Self>) {
		self.woken.store(true, Ordering::Release);
		self.wake_all();
	}
}

struct SharedState {
	latest: Option<Snapshot>,
	in_flight: Option<InFlight>,
	polling: bool,
	next_id: u64,
	waiters: BTreeMap<u64, Waiter>,
}

struct SharedInner<S> {
	source: Arc<S>,
	state: Mutex<SharedState>,
	wakers: Arc<WakerHub>,
}

enum PollStep {
	Ready(Result<Snapshot, Error>),
	Pending,
	Poll(InFlight),
}

impl<S> SharedInner<S> {
	fn lock_state(&self) -> MutexGuard<'_, SharedState> {
		self.state.lock().unwrap_or_else(PoisonError::into_inner)
	}
}

impl<S: SendNetworkSource> SharedInner<S> {
	fn allocate_id(&self) -> u64 {
		let mut state = self.lock_state();
		let id = state.next_id;
		state.next_id = state.next_id.wrapping_add(1);
		id
	}

	fn prepare_poll(&self, id: u64, previous: Snapshot) -> PollStep {
		let mut state = self.lock_state();

		if let Some(waiter) = state.waiters.get_mut(&id) {
			if let Some(result) = waiter.result.take() {
				state.waiters.remove(&id);
				return PollStep::Ready(result);
			}
		} else {
			if (state.in_flight.is_some() || state.polling)
				&& let Some(latest) = state.latest
				&& latest != previous
			{
				return PollStep::Ready(Ok(latest));
			}

			state.waiters.insert(
				id,
				Waiter {
					previous,
					result: None,
				},
			);
		}

		if state.polling {
			return PollStep::Pending;
		}

		if let Some(in_flight) = state.in_flight.take() {
			if self.wakers.woken.swap(false, Ordering::AcqRel) {
				state.polling = true;
				return PollStep::Poll(in_flight);
			}

			state.in_flight = Some(in_flight);
			return PollStep::Pending;
		}

		self.wakers.woken.store(false, Ordering::Release);
		state.polling = true;
		let source = Arc::clone(&self.source);
		let future = Box::pin(async move { source.wait_for_change(previous).await });
		PollStep::Poll(InFlight {
			baseline: previous,
			future,
		})
	}

	fn finish_pending(&self, in_flight: InFlight) {
		let dropped = {
			let mut state = self.lock_state();
			state.polling = false;
			if state.waiters.is_empty() {
				Some(in_flight)
			} else {
				state.in_flight = Some(in_flight);
				None
			}
		};
		drop(dropped);
	}

	fn finish_ready(
		&self,
		id: u64,
		outcome: Result<Snapshot, Error>,
	) -> (Option<Result<Snapshot, Error>>, bool) {
		let mut state = self.lock_state();
		state.polling = false;
		if let Ok(snapshot) = outcome {
			state.latest = Some(snapshot);
		}

		let mut my_result = None;
		let mut wake_others = false;

		for (&waiter_id, waiter) in &mut state.waiters {
			if waiter.result.is_some() {
				if waiter_id != id {
					wake_others = true;
				}
				continue;
			}

			let delivered = match outcome {
				Ok(snapshot) if snapshot != waiter.previous => Some(Ok(snapshot)),
				Ok(_) => None,
				Err(error) => Some(Err(error)),
			};

			if waiter_id == id {
				my_result = delivered;
			} else {
				waiter.result = delivered;
				wake_others = true;
			}
		}

		if my_result.is_some() {
			state.waiters.remove(&id);
		}

		(my_result, wake_others)
	}
}

/// Resets `polling` if an underlying future panics while being polled.
struct PollGuard<'a, S> {
	inner: &'a SharedInner<S>,
	active: bool,
}

impl<S> Drop for PollGuard<'_, S> {
	fn drop(&mut self) {
		if self.active {
			{
				let mut state = self.inner.lock_state();
				state.polling = false;
			}
			self.inner.wakers.wake_all();
		}
	}
}

/// Cancellable future returned by [`SharedSource::wait_for_change`].
struct WaitFuture<S> {
	inner: Arc<SharedInner<S>>,
	previous: Snapshot,
	id: Option<u64>,
}

impl<S: SendNetworkSource> Future for WaitFuture<S> {
	type Output = Result<Snapshot, Error>;

	fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
		let this = self.get_mut();
		let id = *this.id.get_or_insert_with(|| this.inner.allocate_id());

		// Register before checking state so a wakeup racing with this poll can
		// never be missed.
		this.inner.wakers.register(id, cx.waker());

		loop {
			let mut in_flight = match this.inner.prepare_poll(id, this.previous) {
				PollStep::Ready(result) => {
					this.inner.wakers.remove(id);
					this.id = None;
					return Poll::Ready(result);
				}
				PollStep::Pending => return Poll::Pending,
				PollStep::Poll(in_flight) => in_flight,
			};

			let baseline = in_flight.baseline;
			let poll_result = {
				let mut guard = PollGuard {
					inner: &this.inner,
					active: true,
				};
				let fan_out_waker = Waker::from(Arc::clone(&this.inner.wakers));
				let mut sub_cx = Context::from_waker(&fan_out_waker);
				let result = in_flight.future.as_mut().poll(&mut sub_cx);
				guard.active = false;
				result
			};

			match poll_result {
				Poll::Pending => {
					this.inner.finish_pending(in_flight);
					return Poll::Pending;
				}
				Poll::Ready(outcome) => {
					drop(in_flight);
					let (my_result, wake_others) = this.inner.finish_ready(id, outcome);
					if wake_others {
						this.inner.wakers.wake_all_except(id);
					}
					if let Some(result) = my_result {
						this.inner.wakers.remove(id);
						this.id = None;
						return Poll::Ready(result);
					}
					if outcome == Ok(baseline) {
						cx.waker().wake_by_ref();
						return Poll::Pending;
					}
				}
			}
		}
	}
}

impl<S> Drop for WaitFuture<S> {
	fn drop(&mut self) {
		let Some(id) = self.id.take() else {
			return;
		};
		self.inner.wakers.remove(id);
		let (dropped_in_flight, wake_remaining) = {
			let mut state = self.inner.lock_state();
			state.waiters.remove(&id);
			if state.waiters.is_empty() {
				(state.in_flight.take(), false)
			} else {
				(None, self.inner.wakers.woken.load(Ordering::Acquire))
			}
		};
		// Cancel the underlying wait outside the lock.
		drop(dropped_in_flight);
		if wake_remaining {
			self.inner.wakers.wake_all();
		}
	}
}

/// Multiplexes a single underlying `wait_for_change` call across any number of
/// concurrent observers.
///
/// Cloning `SharedSource` creates another handle to the same hub. At most one
/// underlying `wait_for_change` future is active at a time, and dropping the
/// last active observer cancels that underlying wait immediately.
pub struct SharedSource<S> {
	inner: Arc<SharedInner<S>>,
}

impl<S> Clone for SharedSource<S> {
	fn clone(&self) -> Self {
		Self {
			inner: Arc::clone(&self.inner),
		}
	}
}

impl<S: fmt::Debug> fmt::Debug for SharedSource<S> {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		let state = self.inner.lock_state();
		f.debug_struct("SharedSource")
			.field("source", &self.inner.source)
			.field("latest", &state.latest)
			.field("waiters", &state.waiters.len())
			.field("in_flight", &state.in_flight.is_some())
			.finish()
	}
}

impl<S: SendNetworkSource> SharedSource<S> {
	/// Wraps `source` in a shared multi-observer hub.
	pub fn new(source: S) -> Self {
		Self {
			inner: Arc::new(SharedInner {
				source: Arc::new(source),
				state: Mutex::new(SharedState {
					latest: None,
					in_flight: None,
					polling: false,
					next_id: 0,
					waiters: BTreeMap::new(),
				}),
				wakers: Arc::new(WakerHub::new()),
			}),
		}
	}

	/// Reads the current snapshot from the underlying source and records it as
	/// the latest observed reading.
	pub async fn snapshot(&self) -> Result<Snapshot, Error> {
		let result = self.inner.source.snapshot().await;
		if let Ok(snapshot) = result {
			let mut state = self.inner.lock_state();
			state.latest = Some(snapshot);
		}
		result
	}

	/// Waits for a snapshot different from `previous`, sharing one underlying
	/// `wait_for_change` request with every concurrent waiter on this hub.
	pub async fn wait_for_change(&self, previous: Snapshot) -> Result<Snapshot, Error> {
		WaitFuture {
			inner: Arc::clone(&self.inner),
			previous,
			id: None,
		}
		.await
	}

	/// Returns the most recently observed snapshot, if any.
	#[must_use]
	pub fn latest(&self) -> Option<Snapshot> {
		self.inner.lock_state().latest
	}

	/// Returns the number of currently registered change waiters.
	#[must_use]
	pub fn waiter_count(&self) -> usize {
		self.inner.lock_state().waiters.len()
	}
}

impl<S: SendNetworkSource> NetworkSource for SharedSource<S> {
	fn snapshot(&self) -> SourceFuture<'_, Result<Snapshot, Error>> {
		Box::pin(Self::snapshot(self))
	}

	fn wait_for_change(&self, previous: Snapshot) -> SourceFuture<'_, Result<Snapshot, Error>> {
		Box::pin(Self::wait_for_change(self, previous))
	}
}

impl<S: SendNetworkSource> SendNetworkSource for SharedSource<S> {
	fn snapshot(&self) -> SendSourceFuture<'_, Result<Snapshot, Error>> {
		Box::pin(Self::snapshot(self))
	}

	fn wait_for_change(&self, previous: Snapshot) -> SendSourceFuture<'_, Result<Snapshot, Error>> {
		Box::pin(Self::wait_for_change(self, previous))
	}
}

#[cfg(all(not(target_arch = "wasm32"), test))]
mod tests {
	use std::collections::VecDeque;
	use std::sync::atomic::AtomicUsize;

	use futures::channel::oneshot;
	use futures::executor::block_on;
	use futures::task::noop_waker;

	use super::*;
	use crate::Connection;

	fn wifi_online() -> Snapshot {
		Snapshot::connection(Connection::Wifi, Some(true))
	}

	fn offline() -> Snapshot {
		Snapshot::connection(Connection::None, Some(false))
	}

	fn cellular_metered() -> Snapshot {
		Snapshot {
			expensive: Some(true),
			..Snapshot::connection(Connection::Cellular, Some(true))
		}
	}

	/// Scripted test source with separate queues for `snapshot()` and
	/// `wait_for_change()`.
	struct ScriptedSource {
		snapshots: Mutex<VecDeque<Result<Snapshot, Error>>>,
		waits: Mutex<VecDeque<Result<Snapshot, Error>>>,
		wait_inputs: Mutex<Vec<Snapshot>>,
		snapshot_calls: AtomicUsize,
		wait_calls: AtomicUsize,
	}

	impl ScriptedSource {
		fn new(
			snapshots: Vec<Result<Snapshot, Error>>,
			waits: Vec<Result<Snapshot, Error>>,
		) -> Self {
			Self {
				snapshots: Mutex::new(snapshots.into()),
				waits: Mutex::new(waits.into()),
				wait_inputs: Mutex::new(Vec::new()),
				snapshot_calls: AtomicUsize::new(0),
				wait_calls: AtomicUsize::new(0),
			}
		}
	}

	impl NetworkSource for ScriptedSource {
		fn snapshot(&self) -> SourceFuture<'_, Result<Snapshot, Error>> {
			self.snapshot_calls.fetch_add(1, Ordering::Relaxed);
			let next = self
				.snapshots
				.lock()
				.unwrap()
				.pop_front()
				.unwrap_or(Err(Error::Unavailable));
			Box::pin(std::future::ready(next))
		}

		fn wait_for_change(&self, previous: Snapshot) -> SourceFuture<'_, Result<Snapshot, Error>> {
			self.wait_calls.fetch_add(1, Ordering::Relaxed);
			self.wait_inputs.lock().unwrap().push(previous);
			let next = self
				.waits
				.lock()
				.unwrap()
				.pop_front()
				.unwrap_or(Err(Error::Unavailable));
			Box::pin(std::future::ready(next))
		}
	}

	#[test]
	fn observe_changes_pushes_transitions_cleanly() {
		let source = ScriptedSource::new(
			vec![Ok(wifi_online())],
			vec![Ok(offline()), Ok(cellular_metered())],
		);
		let mut seen = Vec::new();
		let mut sleeps = 0_usize;

		let result = block_on(observe_changes(
			&source,
			Duration::from_secs(5),
			|_| {
				sleeps += 1;
				std::future::ready(true)
			},
			|snapshot| {
				seen.push(snapshot);
				seen.len() < 3
			},
		));

		assert_eq!(result, Ok(()));
		assert_eq!(seen, vec![wifi_online(), offline(), cellular_metered()]);
		assert_eq!(sleeps, 0);
		assert_eq!(
			*source.wait_inputs.lock().unwrap(),
			vec![wifi_online(), offline()]
		);
		assert_eq!(source.snapshot_calls.load(Ordering::Relaxed), 1);
		assert_eq!(source.wait_calls.load(Ordering::Relaxed), 2);
	}

	#[test]
	fn observe_changes_falls_back_to_bounded_polling_when_wait_unavailable() {
		let poll_interval = Duration::from_millis(250);
		let source = ScriptedSource::new(
			vec![
				Ok(wifi_online()),
				Ok(wifi_online()), // unchanged: must not emit
				Ok(offline()),     // changed: must emit
				Ok(offline()),     // unchanged: must not emit
				Ok(cellular_metered()),
			],
			vec![Err(Error::Unavailable)],
		);
		let mut seen = Vec::new();
		let mut sleep_durations = Vec::new();

		let result = block_on(observe_changes(
			&source,
			poll_interval,
			|duration| {
				sleep_durations.push(duration);
				// Allow 3 polls, then stop cleanly on the 4th sleep.
				std::future::ready(sleep_durations.len() <= 3)
			},
			|snapshot| {
				seen.push(snapshot);
				true
			},
		));

		assert_eq!(result, Ok(()));
		assert_eq!(seen, vec![wifi_online(), offline()]);
		assert_eq!(sleep_durations, vec![poll_interval; 4]);
		assert_eq!(
			source.wait_calls.load(Ordering::Relaxed),
			1,
			"once Unavailable, wait_for_change must not be called again"
		);
		assert_eq!(source.snapshot_calls.load(Ordering::Relaxed), 4);
	}

	#[test]
	fn observe_changes_exits_cleanly_when_sleep_returns_err() {
		let source = ScriptedSource::new(
			vec![Ok(wifi_online()), Ok(offline())],
			vec![Err(Error::Unavailable)],
		);
		let mut seen = Vec::new();
		let mut sleep_calls = 0_usize;

		let result = block_on(observe_changes(
			&source,
			Duration::from_secs(5),
			|_| {
				sleep_calls += 1;
				std::future::ready(Err::<(), Error>(Error::Unavailable))
			},
			|snapshot| {
				seen.push(snapshot);
				true
			},
		));

		assert_eq!(result, Ok(()));
		assert_eq!(seen, vec![wifi_online()]);
		assert_eq!(sleep_calls, 1);
		assert_eq!(source.snapshot_calls.load(Ordering::Relaxed), 1);
	}

	#[test]
	fn observe_changes_exits_silently_when_initial_snapshot_unavailable() {
		let source = ScriptedSource::new(vec![Err(Error::Unavailable)], vec![]);
		let mut seen = Vec::new();
		let mut sleeps = 0_usize;

		let result = block_on(observe_changes(
			&source,
			Duration::from_secs(5),
			|_| {
				sleeps += 1;
				std::future::ready(true)
			},
			|snapshot| {
				seen.push(snapshot);
				true
			},
		));

		assert_eq!(result, Ok(()));
		assert!(seen.is_empty());
		assert_eq!(sleeps, 0);
		assert_eq!(source.wait_calls.load(Ordering::Relaxed), 0);
	}

	#[test]
	fn observe_changes_propagates_non_unavailable_initial_error() {
		let source = ScriptedSource::new(vec![Err(Error::PermissionDenied)], vec![]);
		let mut seen = Vec::new();

		let result = block_on(observe_changes(
			&source,
			Duration::from_secs(5),
			|_| std::future::ready(true),
			|snapshot| {
				seen.push(snapshot);
				true
			},
		));

		assert_eq!(result, Err(Error::PermissionDenied));
		assert!(seen.is_empty());
	}

	#[test]
	fn observe_changes_stops_immediately_when_initial_callback_returns_false() {
		let source = ScriptedSource::new(vec![Ok(wifi_online())], vec![Ok(offline())]);
		let mut seen = Vec::new();

		let result = block_on(observe_changes(
			&source,
			Duration::from_secs(5),
			|_| std::future::ready(true),
			|snapshot| {
				seen.push(snapshot);
				false
			},
		));

		assert_eq!(result, Ok(()));
		assert_eq!(seen, vec![wifi_online()]);
		assert_eq!(source.wait_calls.load(Ordering::Relaxed), 0);
	}

	#[test]
	fn observe_changes_backs_off_and_polls_on_busy_without_spinning() {
		let poll_interval = Duration::from_millis(100);
		let source = ScriptedSource::new(
			vec![
				Ok(wifi_online()), // initial
				Ok(wifi_online()), // poll after first Busy (unchanged)
				Ok(offline()),     // poll after second Busy (changed!)
			],
			vec![
				Err(Error::Busy),
				Err(Error::Busy),
				Ok(cellular_metered()), // Busy clears; resumes push!
			],
		);
		let mut seen = Vec::new();
		let mut sleeps = Vec::new();

		let result = block_on(observe_changes(
			&source,
			poll_interval,
			|duration| {
				sleeps.push(duration);
				std::future::ready(true)
			},
			|snapshot| {
				seen.push(snapshot);
				seen.len() < 3
			},
		));

		assert_eq!(result, Ok(()));
		assert_eq!(seen, vec![wifi_online(), offline(), cellular_metered()]);
		assert_eq!(sleeps, vec![poll_interval, poll_interval]);
		assert_eq!(source.wait_calls.load(Ordering::Relaxed), 3);
		assert_eq!(source.snapshot_calls.load(Ordering::Relaxed), 3);
	}

	#[test]
	fn observe_changes_exits_cleanly_when_busy_backoff_sleep_fails() {
		let source = ScriptedSource::new(vec![Ok(wifi_online())], vec![Err(Error::Busy)]);
		let mut seen = Vec::new();
		let mut sleeps = 0_usize;

		let result = block_on(observe_changes(
			&source,
			Duration::from_secs(1),
			|_| {
				sleeps += 1;
				std::future::ready(Err::<(), Error>(Error::Cancelled))
			},
			|snapshot| {
				seen.push(snapshot);
				true
			},
		));

		assert_eq!(result, Ok(()));
		assert_eq!(seen, vec![wifi_online()]);
		assert_eq!(sleeps, 1);
		assert_eq!(source.wait_calls.load(Ordering::Relaxed), 1);
	}

	/// A strict single-waiter mock modeling Apple's `NWPathMonitor` and
	/// Android's `ConnectivityManager`: any second concurrent `wait_for_change`
	/// immediately fails with `Error::Busy`.
	struct StrictSingleWaiter {
		current: Mutex<Snapshot>,
		active_waits: Arc<AtomicUsize>,
		peak_active_waits: Arc<AtomicUsize>,
		total_wait_calls: Arc<AtomicUsize>,
		dropped_waits: Arc<AtomicUsize>,
		pending_senders: Mutex<VecDeque<oneshot::Sender<Result<Snapshot, Error>>>>,
	}

	impl StrictSingleWaiter {
		fn new(initial: Snapshot) -> Self {
			Self {
				current: Mutex::new(initial),
				active_waits: Arc::new(AtomicUsize::new(0)),
				peak_active_waits: Arc::new(AtomicUsize::new(0)),
				total_wait_calls: Arc::new(AtomicUsize::new(0)),
				dropped_waits: Arc::new(AtomicUsize::new(0)),
				pending_senders: Mutex::new(VecDeque::new()),
			}
		}

		fn has_pending_wait(&self) -> bool {
			!self.pending_senders.lock().unwrap().is_empty()
		}

		fn push_event(&self, event: Result<Snapshot, Error>) {
			if let Ok(snapshot) = event {
				*self.current.lock().unwrap() = snapshot;
			}
			let sender = self
				.pending_senders
				.lock()
				.unwrap()
				.pop_front()
				.expect("a wait_for_change request must be in flight");
			let _ = sender.send(event);
		}
	}

	struct ActiveWaitGuard {
		active: Arc<AtomicUsize>,
		dropped: Arc<AtomicUsize>,
	}

	impl Drop for ActiveWaitGuard {
		fn drop(&mut self) {
			self.active.fetch_sub(1, Ordering::AcqRel);
			self.dropped.fetch_add(1, Ordering::Relaxed);
		}
	}

	impl SendNetworkSource for StrictSingleWaiter {
		fn snapshot(&self) -> SendSourceFuture<'_, Result<Snapshot, Error>> {
			let snapshot = *self.current.lock().unwrap();
			Box::pin(std::future::ready(Ok(snapshot)))
		}

		fn wait_for_change(
			&self,
			_previous: Snapshot,
		) -> SendSourceFuture<'_, Result<Snapshot, Error>> {
			self.total_wait_calls.fetch_add(1, Ordering::Relaxed);
			let active_now = self.active_waits.fetch_add(1, Ordering::AcqRel) + 1;
			self.peak_active_waits
				.fetch_max(active_now, Ordering::Relaxed);

			if active_now > 1 {
				self.active_waits.fetch_sub(1, Ordering::AcqRel);
				return Box::pin(std::future::ready(Err(Error::Busy)));
			}

			let (sender, receiver) = oneshot::channel();
			self.pending_senders.lock().unwrap().push_back(sender);
			let guard = ActiveWaitGuard {
				active: Arc::clone(&self.active_waits),
				dropped: Arc::clone(&self.dropped_waits),
			};
			Box::pin(async move {
				let _guard = guard;
				receiver.await.unwrap_or(Err(Error::Cancelled))
			})
		}
	}

	#[test]
	fn shared_source_multiplexes_concurrent_observers_without_busy() {
		let backend = Arc::new(StrictSingleWaiter::new(wifi_online()));
		let shared = SharedSource::new(Arc::clone(&backend));

		let mut observer_a = Vec::new();
		let mut observer_b = Vec::new();

		let mut fut_a = Box::pin(observe_changes(
			shared.clone(),
			Duration::from_secs(5),
			|_| std::future::ready(false),
			|snapshot| {
				observer_a.push(snapshot);
				observer_a.len() < 3
			},
		));
		let mut fut_b = Box::pin(observe_changes(
			shared.clone(),
			Duration::from_secs(5),
			|_| std::future::ready(false),
			|snapshot| {
				observer_b.push(snapshot);
				observer_b.len() < 4
			},
		));

		let waker = noop_waker();
		let mut cx = Context::from_waker(&waker);

		// Both observers start and subscribe concurrently.
		assert_eq!(fut_a.as_mut().poll(&mut cx), Poll::Pending);
		assert_eq!(fut_b.as_mut().poll(&mut cx), Poll::Pending);
		assert_eq!(shared.waiter_count(), 2);
		assert_eq!(backend.total_wait_calls.load(Ordering::Relaxed), 1);
		assert_eq!(backend.peak_active_waits.load(Ordering::Relaxed), 1);

		// Transition 1: offline -> wakes both from the single underlying wait.
		backend.push_event(Ok(offline()));
		assert_eq!(fut_a.as_mut().poll(&mut cx), Poll::Pending);
		assert_eq!(fut_b.as_mut().poll(&mut cx), Poll::Pending);
		assert_eq!(backend.total_wait_calls.load(Ordering::Relaxed), 2);
		assert_eq!(backend.peak_active_waits.load(Ordering::Relaxed), 1);

		// Transition 2: metered cellular -> A stops, B continues.
		backend.push_event(Ok(cellular_metered()));
		assert_eq!(fut_a.as_mut().poll(&mut cx), Poll::Ready(Ok(())));
		assert_eq!(fut_b.as_mut().poll(&mut cx), Poll::Pending);
		assert_eq!(shared.waiter_count(), 1);
		assert_eq!(backend.total_wait_calls.load(Ordering::Relaxed), 3);
		assert_eq!(backend.peak_active_waits.load(Ordering::Relaxed), 1);

		// Transition 3: back to Wi-Fi -> B finishes cleanly.
		backend.push_event(Ok(wifi_online()));
		assert_eq!(fut_b.as_mut().poll(&mut cx), Poll::Ready(Ok(())));
		assert_eq!(shared.waiter_count(), 0);
		assert_eq!(backend.active_waits.load(Ordering::Relaxed), 0);
		assert_eq!(backend.peak_active_waits.load(Ordering::Relaxed), 1);

		drop(fut_a);
		drop(fut_b);
		assert_eq!(
			observer_a,
			vec![wifi_online(), offline(), cellular_metered()]
		);
		assert_eq!(
			observer_b,
			vec![wifi_online(), offline(), cellular_metered(), wifi_online()]
		);
	}

	#[test]
	fn shared_source_keeps_wait_alive_until_last_observer_drops() {
		let backend = Arc::new(StrictSingleWaiter::new(wifi_online()));
		let shared = SharedSource::new(Arc::clone(&backend));

		let waker = noop_waker();
		let mut cx = Context::from_waker(&waker);

		let mut wait_a = Box::pin(shared.wait_for_change(wifi_online()));
		let mut wait_b = Box::pin(shared.wait_for_change(wifi_online()));
		assert_eq!(wait_a.as_mut().poll(&mut cx), Poll::Pending);
		assert_eq!(wait_b.as_mut().poll(&mut cx), Poll::Pending);
		assert_eq!(backend.active_waits.load(Ordering::Relaxed), 1);

		// Dropping A must keep the single underlying wait alive for B.
		drop(wait_a);
		assert_eq!(shared.waiter_count(), 1);
		assert_eq!(backend.active_waits.load(Ordering::Relaxed), 1);
		assert_eq!(backend.dropped_waits.load(Ordering::Relaxed), 0);

		backend.push_event(Ok(offline()));
		assert_eq!(wait_b.as_mut().poll(&mut cx), Poll::Ready(Ok(offline())));
		assert_eq!(shared.waiter_count(), 0);
		assert_eq!(backend.active_waits.load(Ordering::Relaxed), 0);

		// Dropping the sole remaining waiter cancels the underlying wait immediately.
		let mut wait_c = Box::pin(shared.wait_for_change(offline()));
		assert_eq!(wait_c.as_mut().poll(&mut cx), Poll::Pending);
		assert_eq!(backend.active_waits.load(Ordering::Relaxed), 1);
		drop(wait_c);
		assert_eq!(shared.waiter_count(), 0);
		assert_eq!(backend.active_waits.load(Ordering::Relaxed), 0);
	}

	#[test]
	fn shared_source_propagates_unavailable_error_to_all_waiters() {
		let backend = Arc::new(StrictSingleWaiter::new(wifi_online()));
		let shared = SharedSource::new(Arc::clone(&backend));

		let waker = noop_waker();
		let mut cx = Context::from_waker(&waker);

		let mut wait_a = Box::pin(shared.wait_for_change(wifi_online()));
		let mut wait_b = Box::pin(shared.wait_for_change(wifi_online()));
		assert_eq!(wait_a.as_mut().poll(&mut cx), Poll::Pending);
		assert_eq!(wait_b.as_mut().poll(&mut cx), Poll::Pending);

		backend.push_event(Err(Error::Unavailable));
		assert_eq!(
			wait_a.as_mut().poll(&mut cx),
			Poll::Ready(Err(Error::Unavailable))
		);
		assert_eq!(
			wait_b.as_mut().poll(&mut cx),
			Poll::Ready(Err(Error::Unavailable))
		);
		assert_eq!(shared.waiter_count(), 0);
	}

	#[test]
	fn shared_source_delivers_latest_immediately_to_lagging_observer() {
		let backend = Arc::new(StrictSingleWaiter::new(offline()));
		let shared = SharedSource::new(Arc::clone(&backend));

		// Observer A snapshots offline() and begins waiting for a change from it.
		assert_eq!(block_on(shared.snapshot()), Ok(offline()));
		assert_eq!(shared.latest(), Some(offline()));

		let waker = noop_waker();
		let mut cx = Context::from_waker(&waker);
		let mut wait_a = Box::pin(shared.wait_for_change(offline()));
		assert_eq!(wait_a.as_mut().poll(&mut cx), Poll::Pending);

		// Lagging observer B still holds wifi_online(); it immediately catches up
		// to offline() without disturbing A's in-flight wait.
		let mut wait_b = Box::pin(shared.wait_for_change(wifi_online()));
		assert_eq!(wait_b.as_mut().poll(&mut cx), Poll::Ready(Ok(offline())));
		assert_eq!(shared.waiter_count(), 1);
		assert_eq!(backend.total_wait_calls.load(Ordering::Relaxed), 1);

		drop(wait_a);
		assert_eq!(backend.active_waits.load(Ordering::Relaxed), 0);
	}

	#[test]
	fn shared_source_wakes_multiple_tasks_under_real_executor() {
		let backend = Arc::new(StrictSingleWaiter::new(wifi_online()));
		let shared = SharedSource::new(Arc::clone(&backend));

		let delivered_a = Arc::new(AtomicUsize::new(0));
		let delivered_b = Arc::new(AtomicUsize::new(0));

		let driver_backend = Arc::clone(&backend);
		let driver_shared = shared.clone();
		let driver_a = Arc::clone(&delivered_a);
		let driver_b = Arc::clone(&delivered_b);
		let driver = std::thread::spawn(move || {
			let wait_for_both = |expected: usize| {
				while driver_a.load(Ordering::Acquire) < expected
					|| driver_b.load(Ordering::Acquire) < expected
					|| driver_shared.waiter_count() < 2
					|| !driver_backend.has_pending_wait()
				{
					std::thread::yield_now();
				}
			};

			wait_for_both(1);
			driver_backend.push_event(Ok(offline()));
			wait_for_both(2);
			driver_backend.push_event(Ok(cellular_metered()));
		});

		let mut seen_a = Vec::new();
		let mut seen_b = Vec::new();
		let (res_a, res_b) = block_on(async {
			futures::join!(
				observe_changes(
					shared.clone(),
					Duration::from_secs(5),
					|_| std::future::ready(false),
					|snapshot| {
						seen_a.push(snapshot);
						delivered_a.store(seen_a.len(), Ordering::Release);
						seen_a.len() < 3
					},
				),
				observe_changes(
					shared.clone(),
					Duration::from_secs(5),
					|_| std::future::ready(false),
					|snapshot| {
						seen_b.push(snapshot);
						delivered_b.store(seen_b.len(), Ordering::Release);
						seen_b.len() < 3
					},
				),
			)
		});

		driver.join().unwrap();
		assert_eq!(res_a, Ok(()));
		assert_eq!(res_b, Ok(()));
		assert_eq!(seen_a, vec![wifi_online(), offline(), cellular_metered()]);
		assert_eq!(seen_b, vec![wifi_online(), offline(), cellular_metered()]);
		assert_eq!(backend.peak_active_waits.load(Ordering::Relaxed), 1);
		assert_eq!(backend.active_waits.load(Ordering::Relaxed), 0);
	}
}
