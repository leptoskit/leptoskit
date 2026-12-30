//! `use_stream`: a stream's items on screen as they arrive.

use std::future::Future;
use std::pin::Pin;
use std::task::Poll;
use std::time::Duration;

use futures::FutureExt;
use futures::Stream;
use futures::StreamExt;
use leptoskit_query::BoxFuture;
use leptoskit_query::SleepError;
use leptoskit_reactive::Executor;
use leptoskit_reactive::batch;
use leptoskit_reactive::prelude::*;

use super::FnError;
use super::live::StreamEvent;
use super::live::client_for;
use crate::StreamOperation;
use crate::live::EndReason;

/// How many items the app may hold before the server waits for it to take
/// some: the stream's initial BDP-adaptive window.
const WINDOW: u32 = 64;

/// Coalescing window after the first item (~60 fps animation frame) so rapid
/// stream bursts trigger one reactive pass instead of one per item.
const FRAME_COALESCE_MS: u64 = 16;

/// Where a stream on screen is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StreamState {
	/// Opening, or waiting for the live connection.
	Opening,
	/// Items are arriving.
	Open,
	/// It sent its last item.
	Done,
	/// It failed, or never opened.
	Failed(FnError),
	/// The connection went before it finished, and it can't resume.
	Interrupted,
}

impl StreamState {
	/// Whether nothing more will arrive.
	#[must_use]
	pub fn is_finished(&self) -> bool {
		matches!(self, Self::Done | Self::Failed(_) | Self::Interrupted)
	}
}

/// What a stream's screen sees: the items so far, and where the stream is.
pub struct StreamHandle<T: Send + Sync + 'static> {
	items: RwSignal<Vec<T>>,
	state: RwSignal<StreamState>,
}

impl<T: Send + Sync + 'static> Clone for StreamHandle<T> {
	fn clone(&self) -> Self {
		*self
	}
}

impl<T: Send + Sync + 'static> Copy for StreamHandle<T> {}

impl<T: Clone + Send + Sync + 'static> StreamHandle<T> {
	/// Every item so far, oldest first.
	pub fn items(&self) -> ReadSignal<Vec<T>> {
		self.items.read_only()
	}

	/// Where the stream is.
	pub fn state(&self) -> ReadSignal<StreamState> {
		self.state.read_only()
	}

	/// Forgets the items so far; new ones keep arriving.
	pub fn clear(&self) {
		self.items.set(Vec::new());
	}
}

/// Opens a stream while the component is mounted, again when its arguments
/// change, and cancels it when it unmounts.
///
/// ```ignore
/// let answer = rpc::use_stream(move || Answer { prompt: prompt.get() });
/// let text = move || answer.items().get().concat();
/// let thinking = move || !answer.state().get().is_finished();
/// ```
///
/// Items arrive as fast as the screen takes them, and the server reads no
/// further ahead than that. The first item renders immediately for zero-delay
/// time-to-first-token; subsequent bursts coalesce into one reactive batch per
/// 16 ms frame. A `resumable` stream opens again from its last item after a
/// reconnect; any other ends as [`Interrupted`](StreamState::Interrupted).
/// Without a live connection, as while the server renders, it stays
/// [`Opening`](StreamState::Opening).
#[track_caller]
pub fn use_stream<S>(args: impl Fn() -> S + Send + Sync + 'static) -> StreamHandle<S::Item>
where
	S: StreamOperation,
	S::Item: Clone + Send + Sync,
{
	let items = RwSignal::new(Vec::new());
	let state = RwSignal::new(StreamState::Opening);
	let open = StoredValue::new(None::<futures::channel::oneshot::Sender<()>>);

	Effect::new_isomorphic(move |_| {
		let args = args();
		// A service's stream is opened over that service's connection.
		let Some(live) = client_for(S::SERVICE) else {
			return;
		};
		// Closing the previous one's channel ends its task, which drops
		// (and so cancels) its stream.
		open.set_value(None);
		let Ok(value) = serde_json::to_value(&args) else {
			state.set(StreamState::Failed(FnError::Invalid(
				"the stream's arguments aren't JSON".to_owned(),
			)));
			return;
		};

		items.set(Vec::new());
		state.set(StreamState::Opening);
		let stream = live.stream(S::NAME, value, WINDOW, S::RESUMABLE);
		let (stop, stopped) = futures::channel::oneshot::channel();
		open.set_value(Some(stop));

		Executor::spawn_local(follow::<S::Item>(stream, stopped, items, state));
	});

	on_cleanup(move || {
		let _ = open.try_set_value(None);
	});

	StreamHandle { items, state }
}

enum FollowEvent {
	Stopped,
	Stream(Option<StreamEvent>),
	Flush(Result<(), SleepError>),
}

/// Puts each of the stream's items on screen until it ends, or the screen
/// stops it. Flushes the first item immediately for zero-delay TTFT, then
/// coalesces bursts into 16 ms reactive batches and flushes immediately on end.
async fn follow<T: serde::de::DeserializeOwned + Send + Sync + 'static>(
	mut stream: super::live::LiveStream,
	mut stopped: futures::channel::oneshot::Receiver<()>,
	items: RwSignal<Vec<T>>,
	state: RwSignal<StreamState>,
) {
	let mut saw_first = false;
	let mut pending: Vec<T> = Vec::new();
	let mut timer_available = leptoskit_query::has_timer();
	let mut flush_timer: Option<BoxFuture<'static, Result<(), SleepError>>> = None;

	loop {
		let event = futures::future::poll_fn(|cx| {
			if Pin::new(&mut stopped).poll(cx).is_ready() {
				return Poll::Ready(FollowEvent::Stopped);
			}
			if let Poll::Ready(event) = Pin::new(&mut stream).poll_next(cx) {
				return Poll::Ready(FollowEvent::Stream(event));
			}
			if let Some(timer) = flush_timer.as_mut()
				&& let Poll::Ready(result) = timer.as_mut().poll(cx)
			{
				return Poll::Ready(FollowEvent::Flush(result));
			}
			Poll::Pending
		})
		.await;

		match event {
			FollowEvent::Stopped => return,
			FollowEvent::Flush(result) => {
				flush_timer = None;
				if result.is_err() {
					timer_available = false;
				}
				if !flush_pending(&mut pending, items, state) {
					return;
				}
			}
			FollowEvent::Stream(Some(StreamEvent::Item(value))) => {
				if let Ok(item) = serde_json::from_value::<T>(value) {
					pending.push(item);
				}

				match drain_ready_items(&mut stream, &mut pending) {
					DrainState::End(reason) => {
						let _ = flush_end(&mut pending, Some(reason), items, state);
						return;
					}
					DrainState::Closed => {
						let _ = flush_end(&mut pending, None, items, state);
						return;
					}
					DrainState::Continue => {}
				}

				if !saw_first || !timer_available {
					saw_first = true;
					flush_timer = None;
					if !flush_pending(&mut pending, items, state) {
						return;
					}
				} else if flush_timer.is_none() {
					flush_timer = Some(leptoskit_query::try_sleep(Duration::from_millis(
						FRAME_COALESCE_MS,
					)));
				}
			}
			FollowEvent::Stream(Some(StreamEvent::End(reason))) => {
				let _ = flush_end(&mut pending, Some(reason), items, state);
				return;
			}
			FollowEvent::Stream(None) => {
				let _ = flush_pending(&mut pending, items, state);
				return;
			}
		}
	}
}

enum DrainState {
	Continue,
	End(EndReason),
	Closed,
}

/// Drains any additional items already queued on `stream` without blocking.
fn drain_ready_items<T: serde::de::DeserializeOwned>(
	stream: &mut super::live::LiveStream,
	pending: &mut Vec<T>,
) -> DrainState {
	while let Some(next) = stream.next().now_or_never() {
		match next {
			Some(StreamEvent::Item(value)) => {
				if let Ok(item) = serde_json::from_value::<T>(value) {
					pending.push(item);
				}
			}
			Some(StreamEvent::End(reason)) => return DrainState::End(reason),
			None => return DrainState::Closed,
		}
	}

	DrainState::Continue
}

fn flush_pending<T: Send + Sync + 'static>(
	pending: &mut Vec<T>,
	items: RwSignal<Vec<T>>,
	state: RwSignal<StreamState>,
) -> bool {
	if pending.is_empty() {
		return state.try_update(opened).is_some();
	}

	batch(|| {
		let _ = items.try_update(|list| list.append(pending));
		state.try_update(opened).is_some()
	})
}

fn flush_end<T: Send + Sync + 'static>(
	pending: &mut Vec<T>,
	reason: Option<EndReason>,
	items: RwSignal<Vec<T>>,
	state: RwSignal<StreamState>,
) -> bool {
	batch(|| {
		if !pending.is_empty() {
			let _ = items.try_update(|list| list.append(pending));
		}
		if let Some(reason) = reason {
			let _ = state.try_set(match reason {
				EndReason::Done => StreamState::Done,
				EndReason::Interrupted => StreamState::Interrupted,
				EndReason::Failed(error) => StreamState::Failed(super::live::fn_error(error)),
			});
		}
		true
	})
}

/// A first item opens the stream.
fn opened(state: &mut StreamState) {
	if *state == StreamState::Opening {
		*state = StreamState::Open;
	}
}
