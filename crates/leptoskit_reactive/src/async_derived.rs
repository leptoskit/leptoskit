//! Reactive asynchronous primitives: [`ArcAsyncDerived`] and [`Action`].
//!
//! Built directly on [`crate::ArcRwSignal`], [`crate::Effect`],
//! [`crate::Owner`], and [`crate::Executor`] with zero external framework
//! dependencies.

use std::future::Future;
use std::future::IntoFuture;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering;
use std::task::Context;
use std::task::Poll;
use std::task::Waker;

use crate::sync::Mutex;

use crate::ArcRwSignal;
use crate::Effect;
use crate::Executor;
use crate::Get;
use crate::GetUntracked;
use crate::RwSignal;
use crate::ScopedFuture;
use crate::Set;
use crate::StoredValue;
use crate::Update;
use crate::With;
use crate::WithUntracked;
use crate::WithValue;

struct AsyncDerivedInner<T> {
	value: ArcRwSignal<Option<T>>,
	generation: AtomicU64,
	waiters: Mutex<Vec<Waker>>,
}

/// A reference-counted reactive asynchronous derived value.
///
/// Re-runs its async fetcher whenever any reactive signal read synchronously
/// inside the fetcher closure changes, discarding superseded runs so stale
/// responses never overwrite fresher ones.
pub struct ArcAsyncDerived<T> {
	inner: Arc<AsyncDerivedInner<T>>,
}

impl<T> Clone for ArcAsyncDerived<T> {
	fn clone(&self) -> Self {
		Self {
			inner: Arc::clone(&self.inner),
		}
	}
}

impl<T> ArcAsyncDerived<T>
where
	T: Send + Sync + 'static,
{
	/// Creates a new [`ArcAsyncDerived`] driven by `fetcher`.
	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	pub fn new<Fu>(fetcher: impl Fn() -> Fu + Send + Sync + 'static) -> Self
	where
		Fu: Future<Output = T> + Send + 'static,
	{
		let inner = Arc::new(AsyncDerivedInner {
			value: ArcRwSignal::new(None),
			generation: AtomicU64::new(0),
			waiters: Mutex::new(Vec::new()),
		});

		let effect_inner = Arc::clone(&inner);
		let _effect = Effect::new_isomorphic(move |_| {
			let run_gen = effect_inner.generation.fetch_add(1, Ordering::AcqRel) + 1;
			let scoped = ScopedFuture::new(fetcher());
			let target = Arc::clone(&effect_inner);
			Executor::spawn(async move {
				let output = scoped.await;
				if target.generation.load(Ordering::Acquire) == run_gen {
					target.value.set(Some(output));
					let wakers = std::mem::take(&mut *target.waiters.lock());
					for waker in wakers {
						waker.wake();
					}
				}
			});
		});

		Self { inner }
	}
}

impl<T: Clone + Send + Sync + 'static> Get for ArcAsyncDerived<T> {
	type Value = Option<T>;

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn get(&self) -> Self::Value {
		self.inner.value.get()
	}

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn try_get(&self) -> Option<Self::Value> {
		self.inner.value.try_get()
	}
}

impl<T: Clone + Send + Sync + 'static> GetUntracked for ArcAsyncDerived<T> {
	type Value = Option<T>;

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn get_untracked(&self) -> Self::Value {
		self.inner.value.get_untracked()
	}

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn try_get_untracked(&self) -> Option<Self::Value> {
		self.inner.value.try_get_untracked()
	}
}

impl<T: Send + Sync + 'static> With for ArcAsyncDerived<T> {
	type Value = Option<T>;

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn with<U>(&self, fun: impl FnOnce(&Self::Value) -> U) -> U {
		self.inner.value.with(fun)
	}

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn try_with<U>(&self, fun: impl FnOnce(&Self::Value) -> U) -> Option<U> {
		self.inner.value.try_with(fun)
	}
}

impl<T: Send + Sync + 'static> WithUntracked for ArcAsyncDerived<T> {
	type Value = Option<T>;

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn with_untracked<U>(&self, fun: impl FnOnce(&Self::Value) -> U) -> U {
		self.inner.value.with_untracked(fun)
	}

	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	fn try_with_untracked<U>(&self, fun: impl FnOnce(&Self::Value) -> U) -> Option<U> {
		self.inner.value.try_with_untracked(fun)
	}
}

/// Future returned by awaiting an [`ArcAsyncDerived`].
pub struct AsyncDerivedFuture<T> {
	inner: Arc<AsyncDerivedInner<T>>,
}

impl<T: Clone + Send + Sync + 'static> Future for AsyncDerivedFuture<T> {
	type Output = T;

	fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
		if let Some(value) = self.inner.value.get_untracked() {
			return Poll::Ready(value);
		}

		let mut waiters = self.inner.waiters.lock();

		if let Some(value) = self.inner.value.get_untracked() {
			return Poll::Ready(value);
		}

		if !waiters.iter().any(|w| w.will_wake(cx.waker())) {
			waiters.push(cx.waker().clone());
		}

		Poll::Pending
	}
}

impl<T: Clone + Send + Sync + 'static> IntoFuture for ArcAsyncDerived<T> {
	type Output = T;
	type IntoFuture = AsyncDerivedFuture<T>;

	fn into_future(self) -> Self::IntoFuture {
		AsyncDerivedFuture { inner: self.inner }
	}
}

type ActionFn<I, O> = dyn Fn(&I) -> Pin<Box<dyn Future<Output = O> + Send>> + Send + Sync;

struct ActionInner<I, O> {
	action_fn: Arc<ActionFn<I, O>>,
	input: RwSignal<Option<I>>,
	value: RwSignal<Option<O>>,
	pending: RwSignal<bool>,
	version: RwSignal<usize>,
	in_flight: Arc<AtomicU64>,
}

/// Arena-owned `Copy` handle for dispatching asynchronous mutations/actions and
/// observing their pending state, input, version, and most recent output.
pub struct Action<I, O> {
	inner: StoredValue<Arc<ActionInner<I, O>>>,
}

impl<I, O> Clone for Action<I, O> {
	fn clone(&self) -> Self {
		*self
	}
}

impl<I, O> Copy for Action<I, O> {}

impl<I, O> Action<I, O>
where
	I: Send + Sync + 'static,
	O: Send + Sync + 'static,
{
	/// Creates a new [`Action`] owned by the current [`Owner`].
	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	#[must_use]
	pub fn new<Fu>(action_fn: impl Fn(&I) -> Fu + Send + Sync + 'static) -> Self
	where
		Fu: Future<Output = O> + Send + 'static,
	{
		let boxed: Arc<ActionFn<I, O>> = Arc::new(move |input: &I| Box::pin(action_fn(input)));
		let inner = Arc::new(ActionInner {
			action_fn: boxed,
			input: RwSignal::new(None),
			value: RwSignal::new(None),
			pending: RwSignal::new(false),
			version: RwSignal::new(0),
			in_flight: Arc::new(AtomicU64::new(0)),
		});
		Self {
			inner: StoredValue::new(inner),
		}
	}

	/// Dispatches a new invocation with `input`.
	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	pub fn dispatch(self, input: I) {
		let inner = self.inner.with_value(Arc::clone);
		let fut = (inner.action_fn)(&input);
		inner.in_flight.fetch_add(1, Ordering::AcqRel);
		inner.input.set(Some(input));
		inner.pending.set(true);

		let scoped = ScopedFuture::new(fut);
		Executor::spawn(async move {
			let output = scoped.await;
			let remaining = inner
				.in_flight
				.fetch_sub(1, Ordering::AcqRel)
				.saturating_sub(1);
			crate::batch(|| {
				inner.value.set(Some(output));
				inner.version.update(|v| *v = v.saturating_add(1));
				if remaining == 0 {
					inner.pending.set(false);
					inner.input.set(None);
				}
			});
		});
	}

	/// Reactive signal holding the most recent completed output, if any.
	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	#[must_use]
	pub fn value(self) -> RwSignal<Option<O>> {
		self.inner.with_value(|inner| inner.value)
	}

	/// Reactive signal indicating whether at least one invocation is currently
	/// in flight.
	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	#[must_use]
	pub fn pending(self) -> RwSignal<bool> {
		self.inner.with_value(|inner| inner.pending)
	}

	/// Reactive signal holding the input of the currently pending invocation.
	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	#[must_use]
	pub fn input(self) -> RwSignal<Option<I>> {
		self.inner.with_value(|inner| inner.input)
	}

	/// Monotonically increasing counter incremented each time an invocation
	/// completes.
	#[cfg_attr(any(test, feature = "diagnostics"), track_caller)]
	#[must_use]
	pub fn version(self) -> RwSignal<usize> {
		self.inner.with_value(|inner| inner.version)
	}
}
