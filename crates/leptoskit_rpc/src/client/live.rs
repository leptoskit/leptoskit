//! The live client: one socket, the queries it watches, and the mutations
//! it runs, shared by every screen.
//!
//! ```ignore
//! // A cached query that updates itself:
//! let messages = rpc::use_live::<Messages>(move || Messages { channel, limit: 50 });
//! ```
//!
//! [`use_live`] runs the query once through the ordinary client — over HTTP
//! or in process while the server renders — and then keeps it current from
//! the socket. Results arrive as whole values or as keyed patches, and both
//! are written into the same `leptoskit_query` cache, so a screen renders a
//! live query exactly as it renders any other.
//!
//! The socket reconnects with exponential backoff and full jitter. It
//! resumes from the last version it applied, so the server sends only the
//! results that changed while it was away, and resends pending mutations
//! with the same request id, which the server's receipts make safe.
//!
//! A mutation or an action sent over the connection resolves only once the
//! connection has applied a transition at or past the version its writes
//! committed at, so the screen already shows them.
//!
//! Mutations and actions dispatched while the connection is down wait in
//! order and go out when it comes back. With
//! [`ClientConfig::offline_queue`](super::ClientConfig::offline_queue), the
//! queue is also kept on the device, so what was dispatched before the app
//! closed goes out when it next starts: mutations with the idempotency key
//! they were dispatched with, so a replay runs once, and actions only if
//! they were never sent. What is kept is stamped as whoever dispatched it,
//! so a client that starts or reconnects as somebody else drops it rather
//! than send it under the new identity.
//!
//! When the app's sign-in changes, [`reauthenticate`] has the connection
//! read as the new identity: a bearer token goes in an `auth` frame on the
//! open connection, and a cookie session reconnects, so every result is
//! read again.
//!
//! In the browser, when two WebSocket upgrades in a row fail, as behind
//! some proxies, the client switches to server-sent events and posts its
//! frames over HTTP: the same frames and the same session on the server,
//! so every hook works the same over either.

use std::any::Any;
use std::any::TypeId;
use std::collections::HashMap;
use std::collections::VecDeque;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::MutexGuard;
use std::sync::OnceLock;
use std::sync::PoisonError;
use std::sync::RwLock;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::AtomicU32;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering;
use std::task::Context;
use std::task::Poll;
use std::time::Duration;

use futures::Stream;
use futures::StreamExt;
use futures::channel::mpsc;
use futures::channel::mpsc::UnboundedReceiver;
use futures::channel::mpsc::UnboundedSender;
use futures::channel::oneshot;
use futures::future::AbortHandle;
use futures::future::Abortable;
use futures::future::Either;
use futures::future::FutureExt;
use futures::stream::Peekable;
use leptoskit_query::BoxFuture;
use leptoskit_query::FocusManager;
use leptoskit_query::MutationHandle;
use leptoskit_query::MutationScope;
use leptoskit_query::OnlineManager;
use leptoskit_query::QueryClient;
use leptoskit_query::QueryHandle;
use leptoskit_query::QueryScope;
use leptoskit_query::SleepError;
use leptoskit_query::StaleTime;
use leptoskit_query::Subscription;
use leptoskit_query::use_mutation;
use leptoskit_query::use_query;
use leptoskit_query::use_query_client;
use leptoskit_reactive::Executor;
use leptoskit_reactive::Update as _;
use leptoskit_reactive::prelude::*;
use serde_json::Value;

use super::Args;
use super::ClientConfig;
use super::Credentials;
use super::FnError;
use super::offline::MAX_OFFLINE_QUEUE_BYTES;
use super::offline::MAX_OFFLINE_QUEUE_CALLS;
use super::offline::OfflinePrecondition;
use super::offline::QueueStore;
use super::offline::QueuedCall;
use super::offline::QueuedKind;
use super::offline::enforce_queue_bounds;
use super::use_rpc_query;
use crate::Channel;
use crate::Operation;
use crate::live::ClientFrame;
use crate::live::EndReason;
use crate::live::FrameReassembler;
use crate::live::PresenceMember;
use crate::live::Reassembled;
use crate::live::Resume;
use crate::live::ResumeQuery;
#[allow(unused_imports, reason = "only a socket build speaks the subprotocol")]
use crate::live::SUBPROTOCOL;
use crate::live::ServerFrame;
use crate::live::Transition;
use crate::live::Update;
#[allow(unused_imports, reason = "only a socket build speaks the subprotocol")]
use crate::live::WIRE_SUBPROTOCOL;
use crate::live::WS_CHUNK_BYTES;
use crate::live::WireError;
use crate::live::apply;
use crate::live::chunk_binary_frame;
use crate::live::decode_wire_frame_cached;
use crate::live::encode_wire_frame_cached;
use crate::live::json_encoded_len;

/// The smallest wait before reconnecting, in milliseconds.
const BACKOFF_START: u64 = 250;

/// The largest wait before reconnecting, in milliseconds.
const BACKOFF_MAX: u64 = 30_000;

/// How long a connection must stay up before the next loss resets reconnect
/// backoff back to [`BACKOFF_START`], in milliseconds. Keeps flapping
/// connections from hammering the server at the minimum delay.
const BACKOFF_RESET_AFTER_MS: u64 = 30_000;

/// How long to wait for any inbound frame after an idle client `ping` before
/// treating the socket as half-open, in milliseconds.
const PING_TIMEOUT_MS: u64 = 10_000;

/// Shorter deadline used after an active wake/resume, offline-transition, or
/// unanswered-request probe, in milliseconds.
const ACTIVE_PROBE_TIMEOUT_MS: u64 = 3_000;

/// How long a pending mutation or action may go without any inbound server
/// frame before the client proactively probes the socket, in milliseconds.
const UNANSWERED_REQUEST_PROBE_MS: u64 = 1_000;

/// Grace window after sending a wake/resume probe before racing a fresh
/// replacement socket alongside the existing one, in milliseconds.
const RESUME_REPLACEMENT_AFTER_MS: u64 = 150;

/// Maximum frames coalesced into one SSE `POST /live/frames` request.
const SSE_BATCH_MAX_FRAMES: usize = 32;

/// Maximum serialized bytes in one SSE `POST /live/frames` request.
#[cfg_attr(
	not(all(
		feature = "web",
		not(feature = "guest"),
		target_arch = "wasm32",
		target_os = "unknown"
	)),
	allow(dead_code, reason = "only browser SSE and tests batch outbound frames")
)]
const SSE_BATCH_MAX_BYTES: usize = crate::live::MAX_FRAME_BYTES / 2;

/// Monotonic timestamp that tracks tokio's paused virtual clock in tests and
/// servers, `std::time::Instant` on other native builds, and `now_ms()` on
/// wasm targets.
#[derive(Clone, Copy, Debug)]
pub(super) enum MonotonicInstant {
	#[cfg(all(not(target_arch = "wasm32"), any(test, feature = "server")))]
	Tokio(tokio::time::Instant),
	#[cfg(not(target_arch = "wasm32"))]
	Std(std::time::Instant),
	#[cfg(target_arch = "wasm32")]
	Millis(u64),
}

impl MonotonicInstant {
	pub(super) fn now() -> Self {
		#[cfg(all(not(target_arch = "wasm32"), any(test, feature = "server")))]
		if tokio::runtime::Handle::try_current().is_ok() {
			return Self::Tokio(tokio::time::Instant::now());
		}

		#[cfg(not(target_arch = "wasm32"))]
		{
			Self::Std(std::time::Instant::now())
		}

		#[cfg(target_arch = "wasm32")]
		{
			Self::Millis(leptoskit_query::now_ms())
		}
	}

	pub(super) fn elapsed_ms(self) -> u64 {
		match self {
			#[cfg(all(not(target_arch = "wasm32"), any(test, feature = "server")))]
			Self::Tokio(instant) => u64::try_from(instant.elapsed().as_millis()).unwrap_or(u64::MAX),
			#[cfg(not(target_arch = "wasm32"))]
			Self::Std(instant) => u64::try_from(instant.elapsed().as_millis()).unwrap_or(u64::MAX),
			#[cfg(target_arch = "wasm32")]
			Self::Millis(start) => leptoskit_query::now_ms().saturating_sub(start),
		}
	}

	#[cfg_attr(
		not(any(
			test,
			feature = "postgres",
			feature = "sqlite",
			all(
				target_arch = "wasm32",
				target_os = "unknown",
				any(feature = "web", feature = "guest")
			)
		)),
		allow(
			dead_code,
			reason = "only used by MultiRouteTransport on wasm clients and db/unit tests"
		)
	)]
	pub(super) fn checked_add_ms(self, millis: u64) -> Self {
		#[cfg(not(target_arch = "wasm32"))]
		let duration = Duration::from_millis(millis);
		match self {
			#[cfg(all(not(target_arch = "wasm32"), any(test, feature = "server")))]
			Self::Tokio(instant) => Self::Tokio(instant.checked_add(duration).unwrap_or(instant)),
			#[cfg(not(target_arch = "wasm32"))]
			Self::Std(instant) => Self::Std(instant.checked_add(duration).unwrap_or(instant)),
			#[cfg(target_arch = "wasm32")]
			Self::Millis(start) => Self::Millis(start.saturating_add(millis)),
		}
	}

	#[cfg_attr(
		not(any(
			test,
			feature = "postgres",
			feature = "sqlite",
			all(
				target_arch = "wasm32",
				target_os = "unknown",
				any(feature = "web", feature = "guest")
			)
		)),
		allow(
			dead_code,
			reason = "only used by MultiRouteTransport on wasm clients and db/unit tests"
		)
	)]
	pub(super) fn remaining_ms_until(self, target: Self) -> u64 {
		match (self, target) {
			#[cfg(all(not(target_arch = "wasm32"), any(test, feature = "server")))]
			(Self::Tokio(now), Self::Tokio(until)) => until
				.checked_duration_since(now)
				.map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX)),
			#[cfg(not(target_arch = "wasm32"))]
			(Self::Std(now), Self::Std(until)) => until
				.checked_duration_since(now)
				.map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX)),
			#[cfg(target_arch = "wasm32")]
			(Self::Millis(now), Self::Millis(until)) => until.saturating_sub(now),
			#[cfg(all(not(target_arch = "wasm32"), any(test, feature = "server")))]
			_ => 0,
		}
	}
}

/// Equal-jitter exponential backoff in milliseconds.
///
/// At `attempt == 0`, picks uniformly in `[BACKOFF_START, BACKOFF_START * 2]`
/// (`[250ms, 500ms]`); each subsequent failure doubles the ceiling up to
/// `BACKOFF_MAX` (`30s`), keeping the floor at half the ceiling (`[15s, 30s]`
/// at cap) so reconnect storms desynchronize without collapsing to zero.
fn jittered_backoff_ms(attempt: u32, random: u64) -> u64 {
	let shift = attempt.saturating_add(1).min(20);
	let ceiling = BACKOFF_START
		.saturating_mul(1_u64 << shift)
		.min(BACKOFF_MAX);
	let floor = (ceiling / 2).max(BACKOFF_START.min(ceiling));
	let span = ceiling.saturating_sub(floor);

	if span == 0 {
		floor
	} else {
		floor.saturating_add(random % span.saturating_add(1))
	}
}

/// Lightweight `SplitMix64` jitter source that works on native and wasm without
/// external randomness dependencies.
fn next_jitter_u64() -> u64 {
	static STATE: AtomicU64 = AtomicU64::new(0);
	let mut x = STATE.fetch_add(0x9e37_79b9_7f4a_7c15, Ordering::Relaxed);

	if x == 0 {
		let seed = leptoskit_query::now_ms() ^ 0xa076_1d64_78bd_642f;
		STATE.store(seed, Ordering::Relaxed);
		x = seed.wrapping_add(0x9e37_79b9_7f4a_7c15);
	}

	x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
	x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
	x ^ (x >> 31)
}

/// Packs serialized JSON client frames into JSON array bodies (`[f1,f2,...]`)
/// bounded by `max_frames` and `max_bytes` per request, always emitting at
/// least one frame per batch even if that single frame exceeds `max_bytes`.
#[cfg_attr(
	not(any(
		test,
		all(
			feature = "web",
			not(feature = "guest"),
			target_arch = "wasm32",
			target_os = "unknown"
		)
	)),
	allow(dead_code, reason = "only browser SSE and tests batch outbound frames")
)]
fn encode_frame_batches(frames: &[String], max_frames: usize, max_bytes: usize) -> Vec<String> {
	let max_frames = max_frames.max(1);
	let mut batches = Vec::new();
	let mut current = String::new();
	let mut count = 0_usize;

	for frame in frames {
		let sep = usize::from(count > 0);
		let projected = if count == 0 {
			1 + frame.len() + 1
		} else {
			current.len() + sep + frame.len() + 1
		};

		if count > 0 && (count >= max_frames || projected > max_bytes) {
			current.push(']');
			batches.push(std::mem::take(&mut current));
			count = 0;
		}

		if count == 0 {
			current.push('[');
		} else {
			current.push(',');
		}

		current.push_str(frame);
		count += 1;
	}

	if count > 0 {
		current.push(']');
		batches.push(current);
	}

	batches
}

/// One raw WebSocket message (JSON text or LKW v1 binary).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum WireMessage {
	Text(String),
	#[cfg_attr(
		not(any(
			test,
			feature = "live",
			all(target_arch = "wasm32", any(feature = "web", feature = "guest"))
		)),
		allow(
			dead_code,
			reason = "only socket and in-memory live transports emit binary frames"
		)
	)]
	Binary(Vec<u8>),
}

/// What a connection's transport does: open a socket, send text or binary, and
/// read the next frame.
pub(crate) trait Transport: Send + Sync + 'static {
	fn connect(&self) -> BoxFuture<'static, Result<Box<dyn Connection>, String>>;

	/// Optional wait before probing for a higher-ranked make-before-break route
	/// while connected on a fallback route. Returns `None` when already on the
	/// best route or when multi-route upgrading is not configured.
	fn upgrade_probe_delay(&self) -> Option<Duration> {
		None
	}

	/// Attempts to open a higher-ranked route in the background without closing
	/// the currently active fallback connection.
	fn probe_better_route(
		&self,
	) -> Option<BoxFuture<'static, Result<Box<dyn Connection>, String>>> {
		None
	}

	/// Commits a pending make-before-break upgrade once the client cuts over
	/// to the newly dialed higher-ranked connection.
	fn commit_upgrade(&self) {}

	/// Notifies the transport that the active connection dropped after
	/// `uptime_ms` so flapping routes enter anti-flap cooldown.
	fn on_active_connection_lost(&self, _uptime_ms: u64) {}

	/// Notifies the transport that the host network changed (for example an
	/// egress IP or interface switch), clearing transient route silence timers.
	fn on_network_change(&self) {}
}

/// One open socket.
pub(crate) trait Connection: Send + Sync {
	/// Whether this connection negotiated `leptoskit.live.v1.wire` binary LKW
	/// v1 framing instead of JSON text frames.
	fn is_wire(&self) -> bool {
		false
	}

	fn send(&self, text: String) -> BoxFuture<'static, Result<(), String>>;

	/// Sends one binary WebSocket message (`leptoskit.live.v1.wire`).
	fn send_binary(&self, _bytes: Vec<u8>) -> BoxFuture<'static, Result<(), String>> {
		Box::pin(std::future::ready(Err(
			"binary wire frames are unsupported on this transport".to_owned(),
		)))
	}

	/// Sends several serialized frames together when the transport supports
	/// batching (such as SSE `POST /live/frames`). Returning `Err(frames)`
	/// falls back to sending each frame individually with [`send`](Self::send).
	fn send_batch(
		&self,
		frames: Vec<String>,
	) -> Result<BoxFuture<'static, Result<(), String>>, Vec<String>> {
		Err(frames)
	}

	fn next(&self) -> BoxFuture<'static, Result<Option<String>, String>>;

	/// Reads the next text or binary WebSocket message. Defaults to wrapping
	/// [`next`](Self::next) as [`WireMessage::Text`].
	fn next_message(&self) -> BoxFuture<'static, Result<Option<WireMessage>, String>> {
		let future = self.next();
		Box::pin(async move { future.await.map(|opt| opt.map(WireMessage::Text)) })
	}
}

/// Cumulative serialized bytes transmitted and received across a [`LiveClient`]'s
/// live connections.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WireStats {
	/// Total serialized bytes transmitted over live sockets (text or binary).
	pub tx_bytes: u64,
	/// Total serialized bytes received over live sockets (text or binary).
	pub rx_bytes: u64,
}

/// A live connection shared by every hook in the app.
pub struct LiveClient {
	inner: Arc<Inner>,
}

struct Inner {
	transport: Arc<dyn Transport>,
	credentials: Option<Arc<dyn Credentials>>,
	/// The authorization header of the last auth frame sent, if any: what a
	/// refresh renews, and the stamp a queued call is kept and replayed by.
	authorization: Mutex<Option<String>>,
	commands: UnboundedSender<Command>,
	subscribers: Mutex<HashMap<u32, Subscriber>>,
	/// Deduplicated shared subscriptions keyed by `(query_name, canonical_args_json)`.
	shared_subs: Mutex<HashMap<(&'static str, String), SharedSub>>,
	next_listener_id: AtomicU64,
	channels: Mutex<HashMap<String, JoinedChannel>>,
	pending: Mutex<HashMap<u32, oneshot::Sender<Result<Value, WireError>>>>,
	mutations: Mutex<HashMap<u32, PendingMutation>>,
	actions: Mutex<HashMap<u32, PendingAction>>,
	/// Mutations and actions waiting for an answer, in the order they were
	/// dispatched, which is the order they go out in.
	queue: Mutex<VecDeque<u32>>,
	streams: Mutex<HashMap<u32, OpenStream>>,
	/// Answered calls waiting for a transition to reach their version.
	waiting: Mutex<Vec<Waiting>>,
	next_id: AtomicU32,
	/// Which handshake's frames a subscription was last sent in, so a
	/// subscription made before the connection opened is sent once, not
	/// again by the command that woke it.
	connection: AtomicU64,
	version: AtomicU64,
	/// Exponentially-weighted moving average RTT in milliseconds (`0` when not
	/// yet measured), shared with active streams for BDP-adaptive credit windows.
	ewma_rtt_ms: Arc<AtomicU64>,
	/// Total serialized bytes transmitted across live connections.
	tx_bytes: AtomicU64,
	/// Total serialized bytes received across live connections.
	rx_bytes: AtomicU64,
	/// Server change-log epoch from the last `welcome` frame, echoed back in
	/// `hello.resume.epoch` so a restarted or restored server forces a full
	/// snapshot instead of replaying an unrelated delta log.
	epoch: Mutex<Option<String>>,
	/// Set when the app's sign-in changed, until the connection reads as
	/// the new identity.
	reauthenticate: AtomicBool,
	/// Authentication frames sent but not yet acknowledged, in wire order.
	auth_pending: AtomicU32,
	/// Where the queue is kept between runs of the app, when it is.
	offline: Option<Offline>,
	/// Whether what the device kept is back on the queue: until then,
	/// writing the queue would lose it.
	restored: AtomicBool,
	/// Whether calls wait for the connection rather than going over HTTP
	/// while it is down.
	queue_offline: bool,
	/// Optional causal precondition evaluated before replaying queued offline
	/// calls after a reconnect.
	precondition: Mutex<Option<Arc<dyn OfflinePrecondition>>>,
	status: Mutex<LiveStatus>,
	watchers: Mutex<Vec<UnboundedSender<LiveStatus>>>,
	/// Subscriptions to process-wide online and focus managers, kept alive for
	/// the lifetime of `Inner`.
	_lifecycle: Mutex<Vec<Subscription>>,
}

/// One underlying server subscription multiplexed across every mounted
/// `use_live` or `use_live_paginated` hook watching the same `(query, args)` pair.
struct SharedSub {
	sub_id: u32,
	/// Latest JSON result wrapped in `Arc` so fan-out and in-place patching via
	/// `Arc::make_mut` avoid deep-cloning the JSON tree.
	shadow: Option<Arc<Value>>,
	/// Latest shared value wrapper caching one decoded typed output across all
	/// viewers and late joiners.
	latest: Option<Arc<SharedValue>>,
	/// Most recent subscription error, if any.
	last_error: Option<WireError>,
	listeners: HashMap<u64, UnboundedSender<SharedUpdate>>,
	initial_waiters: Vec<oneshot::Sender<Result<Arc<SharedValue>, WireError>>>,
	abort: AbortHandle,
}

/// A shared JSON update paired with a lazily populated typed decode cache so
/// multiple hooks watching the same live query deserialize once instead of N times.
#[derive(Debug)]
pub(crate) struct SharedValue {
	value: Arc<Value>,
	decoded: OnceLock<(TypeId, Arc<dyn Any + Send + Sync>)>,
}

impl PartialEq for SharedValue {
	fn eq(&self, other: &Self) -> bool {
		self.value == other.value
	}
}

impl SharedValue {
	pub(crate) fn new(value: Arc<Value>) -> Self {
		Self {
			value,
			decoded: OnceLock::new(),
		}
	}

	/// Decodes the shared JSON value into `T` directly from `&Value` without
	/// cloning the JSON tree, reusing the first decoded `T` across listeners.
	pub(crate) fn decode<T>(&self) -> Result<T, serde_json::Error>
	where
		T: serde::de::DeserializeOwned + Clone + Send + Sync + 'static,
	{
		let type_id = TypeId::of::<T>();
		if let Some((cached_id, cached)) = self.decoded.get()
			&& *cached_id == type_id
			&& let Some(typed) = cached.downcast_ref::<T>()
		{
			return Ok(typed.clone());
		}

		let value = T::deserialize(self.value.as_ref())?;
		let _ = self.decoded.set((type_id, Arc::new(value.clone())));
		Ok(value)
	}
}

/// An update fanned out from a multiplexed [`SharedSub`].
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum SharedUpdate {
	Value(Arc<SharedValue>),
	Err(WireError),
}

/// The device's copy of the queue, and the task that writes it, in order.
struct Offline {
	store: Arc<dyn QueueStore>,
	saves: UnboundedSender<Save>,
}

/// One write of the queue, and who waits for it to land.
struct Save {
	calls: Vec<QueuedCall>,
	done: Option<oneshot::Sender<()>>,
}

struct Subscriber {
	name: String,
	args: Value,
	sender: UnboundedSender<Update>,
	/// Whether it has its first value, so a reconnect can resume it
	/// rather than subscribe again.
	ready: bool,
	/// The connection whose handshake last sent this subscription, ready
	/// in the hello or waiting for its first value. The queued command
	/// that woke that handshake then leaves it alone.
	sent: Option<u64>,
}

struct PendingAction {
	name: String,
	args: Value,
	/// A stamp of whoever dispatched it: only they send it.
	as_identity: Option<String>,
	/// Optional causal state observed when queued.
	seen_state: Option<String>,
	/// Whether it went out on the current connection, which, if it drops,
	/// leaves the action's fate unknown.
	sent: bool,
	/// Cached JSON-encoded byte size for `O(1)` queue limit enforcement.
	estimated_bytes: usize,
}

struct Waiting {
	version: u64,
	sender: oneshot::Sender<Result<Value, WireError>>,
	answer: Value,
}

struct PendingMutation {
	name: String,
	args: Value,
	key: Option<String>,
	/// A stamp of whoever dispatched it: only they send it again.
	as_identity: Option<String>,
	/// Optional causal state observed when queued.
	seen_state: Option<String>,
	/// Whether it has ever been sent on any connection attempt.
	attempted: bool,
	/// Whether it went out on the current connection.
	sent: bool,
	/// Cached JSON-encoded byte size for `O(1)` queue limit enforcement.
	estimated_bytes: usize,
}

struct JoinedChannel {
	name: String,
	args: Value,
	state: Value,
	sender: UnboundedSender<ChannelEvent>,
}

/// A stream the app holds open.
struct OpenStream {
	name: String,
	args: Value,
	resumable: bool,
	/// How many items the app may hold before it has taken some.
	window: u32,
	/// Where a resumable stream reached: its last item's cursor.
	cursor: Option<Value>,
	/// Whether it went out on the current connection.
	opened: bool,
	counts: Arc<StreamCounts>,
	sender: UnboundedSender<StreamEvent>,
}

/// Minimum window size for BDP-adaptive stream flow control (streams opened
/// with smaller explicit windows keep their exact fixed window).
const MIN_ADAPTIVE_STREAM_WINDOW: u32 = 16;

/// Maximum window size for BDP-adaptive stream flow control.
const MAX_ADAPTIVE_STREAM_WINDOW: u32 = 1024;

/// How many of a stream's items the app holds, how many it has taken since the
/// last credit, and its BDP-adapted credit window.
struct StreamCounts {
	buffered: AtomicU32,
	taken: AtomicU32,
	window: AtomicU32,
	base_window: u32,
	adaptive: bool,
	rtt_ms: Arc<AtomicU64>,
}

impl StreamCounts {
	fn new(window: u32, rtt_ms: Arc<AtomicU64>) -> Self {
		let base = window.max(1);
		Self {
			buffered: AtomicU32::new(0),
			taken: AtomicU32::new(0),
			window: AtomicU32::new(base),
			base_window: base,
			adaptive: base >= MIN_ADAPTIVE_STREAM_WINDOW,
			rtt_ms,
		}
	}

	/// Computes the next credit grant when the consumer has drained at least
	/// half the current window, adapting the window to the link's smoothed RTT
	/// and client buffer depth (BDP flow control).
	fn on_item_taken(&self) -> u32 {
		let buffered = self
			.buffered
			.fetch_sub(1, Ordering::Relaxed)
			.saturating_sub(1);
		let taken = self.taken.fetch_add(1, Ordering::Relaxed) + 1;
		let current_window = self.window.load(Ordering::Relaxed).max(1);

		if taken < (current_window / 2).max(1) {
			return 0;
		}

		let taken = self.taken.swap(0, Ordering::Relaxed);
		if taken == 0 {
			return 0;
		}

		if !self.adaptive {
			return taken;
		}

		let rtt = self.rtt_ms.load(Ordering::Relaxed);
		let target = adaptive_stream_window(self.base_window, current_window, rtt, buffered);
		match target.cmp(&current_window) {
			std::cmp::Ordering::Greater => {
				self.window.store(target, Ordering::Relaxed);
				taken.saturating_add(target - current_window)
			}
			std::cmp::Ordering::Less => {
				let shrink = (current_window - target).min(taken.saturating_sub(1));
				self.window
					.store(current_window - shrink, Ordering::Relaxed);
				taken - shrink
			}
			std::cmp::Ordering::Equal => taken,
		}
	}
}

/// Computes the target BDP-adaptive stream credit window in `[16, 1024]`:
/// grows proportionally with link RTT when the consumer is keeping up, and
/// contracts toward `MIN_ADAPTIVE_STREAM_WINDOW` when buffered items accumulate.
fn adaptive_stream_window(
	base_window: u32,
	current_window: u32,
	rtt_ms: u64,
	buffered: u32,
) -> u32 {
	if rtt_ms == 0 {
		return base_window;
	}

	if buffered >= (current_window.saturating_mul(3) / 4).max(1) {
		return (current_window / 2).max(MIN_ADAPTIVE_STREAM_WINDOW.min(base_window));
	}

	if buffered <= current_window / 4 {
		let bdp_scale = u32::try_from(1_u64.saturating_add(rtt_ms / 50)).unwrap_or(16);
		let desired = base_window
			.saturating_mul(bdp_scale)
			.clamp(MIN_ADAPTIVE_STREAM_WINDOW, MAX_ADAPTIVE_STREAM_WINDOW);
		// Grow smoothly (at most 2x per window cycle) to avoid overshooting.
		return desired.min(current_window.saturating_mul(2));
	}

	current_window
}

/// What happened in a channel.
#[derive(Clone, Debug, PartialEq)]
pub enum ChannelEvent {
	/// Someone else sent a message.
	Signal {
		/// Who sent it, when the server can say.
		from: Option<String>,
		/// The message.
		message: Value,
	},
	/// Who is in the channel now.
	Presence(Vec<PresenceMember>),
	/// The server refused the join, or the identity lost access.
	Error(WireError),
}

/// What happened on a stream.
#[derive(Clone, Debug, PartialEq)]
pub enum StreamEvent {
	/// The next item.
	Item(Value),
	/// It ended, and nothing more comes.
	End(EndReason),
}

/// Where the live connection is, for a connection banner.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LiveState {
	/// Opening the first connection.
	Connecting,
	/// Connected, with every result at least as new as `version`.
	Live {
		/// The last version the connection applied.
		version: u64,
	},
	/// The connection dropped: trying again, for the `attempt`th time, in
	/// `next_in`.
	Reconnecting {
		/// How many attempts have failed in a row.
		attempt: u32,
		/// How long until the next one.
		next_in: Duration,
	},
	/// No live connection: for example during server rendering, or when the
	/// host cannot schedule a reconnect. New work or credentials can try again.
	Offline,
}

/// The live connection and what waits for it, as [`use_live_status`]
/// reports them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LiveStatus {
	/// Where the connection is.
	pub state: LiveState,
	/// How many mutations and actions wait for an answer, including ones
	/// dispatched while the connection was down.
	pub queued: usize,
}

impl LiveStatus {
	/// No connection, and nothing waiting.
	pub const OFFLINE: Self = Self {
		state: LiveState::Offline,
		queued: 0,
	};

	/// Whether the connection is open.
	#[must_use]
	pub fn is_live(&self) -> bool {
		matches!(self.state, LiveState::Live { .. })
	}
}

enum Command {
	Subscribe(u32),
	Unsubscribe(u32),
	Mutate(u32),
	Act(u32),
	Join(String),
	Leave(String),
	Signal(String, Value),
	Stream(u32),
	Credit(u32, u32),
	Cancel(u32),
	Reauthenticate,
	RefreshCredentials { refused: bool },
	Reconnect,
	Probe { race_replacement: bool },
	NetworkChanged,
	FlushOfflineQueue,
	OnlineChanged(bool),
	FocusChanged(bool),
}

/// Handle to a multiplexed subscription obtained via
/// [`LiveClient::subscribe_shared`]. Dropping it detaches this listener and
/// unsubscribes from the server once the last listener for `(query, args)`
/// leaves.
pub(crate) struct SharedSubscription {
	inner: Arc<Inner>,
	key: (&'static str, String),
	listener_id: u64,
}

impl Drop for SharedSubscription {
	fn drop(&mut self) {
		let remove_sub = {
			let mut shared = self.inner.shared_subs();
			if let Some(entry) = shared.get_mut(&self.key) {
				entry.listeners.remove(&self.listener_id);
				if entry.listeners.is_empty() {
					shared.remove(&self.key).map(|entry| {
						entry.abort.abort();
						entry.sub_id
					})
				} else {
					None
				}
			} else {
				None
			}
		};

		if let Some(sub_id) = remove_sub {
			self.inner.subscribers().remove(&sub_id);
			let _ = self
				.inner
				.commands
				.unbounded_send(Command::Unsubscribe(sub_id));
		}
	}
}

impl LiveClient {
	/// A client over `transport`, connected to `config`'s server.
	pub(crate) fn new(config: &ClientConfig, transport: Arc<dyn Transport>) -> Self {
		ensure_browser_executor();
		leptoskit_query::install_browser_listeners();
		install_native_network_listener();
		let (commands, receiver) = mpsc::unbounded();
		let online_commands = commands.clone();
		let online_sub = OnlineManager::subscribe(move |online| {
			let _ = online_commands.unbounded_send(Command::OnlineChanged(online));
		});
		let focus_commands = commands.clone();
		let focus_sub = FocusManager::subscribe(move |focused| {
			let _ = focus_commands.unbounded_send(Command::FocusChanged(focused));
		});
		let store = config.offline_store.clone().or_else(|| {
			config
				.offline_queue
				.then(super::offline::platform_store)
				.flatten()
		});
		let offline = store.map(|store| {
			let (saves, pending) = mpsc::unbounded();
			Executor::spawn_local(save_queue(Arc::clone(&store), pending));
			Offline { store, saves }
		});
		let inner = Arc::new(Inner {
			transport,
			credentials: config.credentials.clone(),
			authorization: Mutex::new(None),
			commands,
			subscribers: Mutex::new(HashMap::new()),
			shared_subs: Mutex::new(HashMap::new()),
			next_listener_id: AtomicU64::new(1),
			channels: Mutex::new(HashMap::new()),
			pending: Mutex::new(HashMap::new()),
			mutations: Mutex::new(HashMap::new()),
			actions: Mutex::new(HashMap::new()),
			queue: Mutex::new(VecDeque::new()),
			streams: Mutex::new(HashMap::new()),
			waiting: Mutex::new(Vec::new()),
			next_id: AtomicU32::new(1),
			connection: AtomicU64::new(0),
			version: AtomicU64::new(0),
			ewma_rtt_ms: Arc::new(AtomicU64::new(0)),
			tx_bytes: AtomicU64::new(0),
			rx_bytes: AtomicU64::new(0),
			epoch: Mutex::new(None),
			reauthenticate: AtomicBool::new(false),
			auth_pending: AtomicU32::new(0),
			queue_offline: config.offline_queue || offline.is_some(),
			precondition: Mutex::new(None),
			restored: AtomicBool::new(offline.is_none()),
			offline,
			status: Mutex::new(LiveStatus {
				state: LiveState::Connecting,
				queued: 0,
			}),
			watchers: Mutex::new(Vec::new()),
			_lifecycle: Mutex::new(vec![online_sub, focus_sub]),
		});
		Executor::spawn_local(run(Arc::clone(&inner), receiver));
		Self { inner }
	}

	/// The version of the last transition the connection applied: every
	/// result it holds includes every commit up to it.
	#[must_use]
	pub fn version(&self) -> u64 {
		self.inner.version.load(Ordering::Relaxed)
	}

	/// Exponentially-weighted smoothed round-trip time observed on the active
	/// live connection, in milliseconds, or `None` before a ping/probe reply
	/// has been measured.
	#[must_use]
	pub fn rtt_ms(&self) -> Option<u64> {
		let rtt = self.inner.ewma_rtt_ms.load(Ordering::Relaxed);
		(rtt > 0).then_some(rtt)
	}

	/// Cumulative serialized wire bytes transmitted and received across this
	/// client's live connections.
	#[must_use]
	pub fn wire_stats(&self) -> WireStats {
		WireStats {
			tx_bytes: self.inner.tx_bytes.load(Ordering::Relaxed),
			rx_bytes: self.inner.rx_bytes.load(Ordering::Relaxed),
		}
	}

	/// The server change-log epoch announced in the last `welcome` frame, if
	/// the server sent one.
	#[must_use]
	pub fn epoch(&self) -> Option<String> {
		lock(&self.inner.epoch).clone()
	}

	/// Probes the open connection (or wakes a backing-off reconnect) to check
	/// liveness immediately — for example after system sleep, a network switch,
	/// or a foreground resume. If the existing socket stays silent past the
	/// grace window, a replacement socket is raced beside it.
	pub fn probe(&self) {
		let _ = self.inner.commands.unbounded_send(Command::Probe {
			race_replacement: true,
		});
	}

	/// Notifies the client that the host's network path changed (such as a
	/// local egress IP or interface transition): clears transient route
	/// silence timers, probes the active socket with replacement racing, and
	/// initiates a make-before-break probe for any higher-ranked route.
	pub fn notify_network_change(&self) {
		let _ = self.inner.commands.unbounded_send(Command::NetworkChanged);
	}

	/// Installs a causal precondition evaluated before replaying queued
	/// offline calls on reconnect or flush. Returning `false` drops the stale
	/// call and fails its caller with `409 Conflict`
	/// (`code = "offline_precondition_failed"`).
	pub fn set_offline_precondition(&self, check: impl OfflinePrecondition) {
		*lock(&self.inner.precondition) = Some(Arc::new(check));
	}

	/// Removes any previously installed [`OfflinePrecondition`].
	pub fn clear_offline_precondition(&self) {
		*lock(&self.inner.precondition) = None;
	}

	/// Wakes reconnection (when backing off or offline) or immediately drains
	/// any unsent queued calls on the open connection.
	pub fn flush_offline_queue(&self) {
		let _ = self
			.inner
			.commands
			.unbounded_send(Command::FlushOfflineQueue);
	}

	/// Where the connection is, and how much waits for it.
	#[must_use]
	pub fn status(&self) -> LiveStatus {
		*self.inner.status()
	}

	/// Each change of [`status`](Self::status), from now on.
	#[must_use]
	pub fn watch_status(&self) -> UnboundedReceiver<LiveStatus> {
		let (sender, receiver) = mpsc::unbounded();
		self.inner.watchers().push(sender);
		receiver
	}

	/// Whether a mutation sent now goes over this connection: it is open,
	/// or the app asked for calls to wait for it.
	#[must_use]
	pub fn carries_calls(&self) -> bool {
		self.inner.queue_offline || self.status().is_live()
	}

	/// Has the connection read as whoever the app's credentials now say,
	/// after a sign-in, a sign-out, or a renewed token: a bearer token goes
	/// in an `auth` frame, and a cookie session reconnects. Every
	/// subscription and channel is checked again as the new identity, and
	/// a stream opened as the old one ends as interrupted.
	pub fn reauthenticate(&self) {
		self.inner.reauthenticate.store(true, Ordering::SeqCst);
		let _ = self.inner.commands.unbounded_send(Command::Reauthenticate);
	}

	/// Watches `query` with `args`, starting now. The returned receiver
	/// yields each change; call [`unsubscribe`](Self::unsubscribe) to stop.
	pub fn subscribe(&self, query: &'static str, args: Value) -> (u32, UnboundedReceiver<Update>) {
		let id = self.inner.next_id.fetch_add(1, Ordering::Relaxed);
		let (sender, receiver) = mpsc::unbounded();
		self.inner.subscribers().insert(
			id,
			Subscriber {
				name: query.to_owned(),
				args,
				sender,
				ready: false,
				sent: None,
			},
		);
		let _ = self.inner.commands.unbounded_send(Command::Subscribe(id));
		(id, receiver)
	}

	/// Stops watching `id`.
	pub fn unsubscribe(&self, id: u32) {
		self.inner.subscribers().remove(&id);
		let _ = self.inner.commands.unbounded_send(Command::Unsubscribe(id));
	}

	/// Multiplexed subscription keyed by `(query, canonical_args_json)`.
	///
	/// Every caller watching the same query and arguments shares one server
	/// subscription and one shadow JSON value patched in place. Late joiners
	/// receive the current shadow value immediately without a second server
	/// round-trip. Dropping the returned [`SharedSubscription`] detaches the
	/// listener and sends `unsub` once the last listener leaves.
	pub(crate) fn subscribe_shared(
		&self,
		query: &'static str,
		args: Value,
	) -> (SharedSubscription, UnboundedReceiver<SharedUpdate>) {
		let canonical = serde_json::to_string(&args).unwrap_or_default();
		let mut args = Some(args);
		self.subscribe_shared_with_key(query, canonical, move || args.take())
			.expect("args is always present")
	}

	/// Like [`subscribe_shared`](Self::subscribe_shared), reusing a caller's
	/// pre-serialized canonical JSON key and skipping `make_args` entirely when
	/// a shared subscription for `(query, canonical)` is already active.
	pub(crate) fn subscribe_shared_with_key(
		&self,
		query: &'static str,
		canonical: String,
		make_args: impl FnOnce() -> Option<Value>,
	) -> Option<(SharedSubscription, UnboundedReceiver<SharedUpdate>)> {
		let key = (query, canonical);
		let listener_id = self.inner.next_listener_id.fetch_add(1, Ordering::Relaxed);
		let (sender, receiver) = mpsc::unbounded();

		let spawn = {
			let mut shared = self.inner.shared_subs();
			if let Some(entry) = shared.get_mut(&key) {
				if let Some(latest) = &entry.latest {
					let _ = sender.unbounded_send(SharedUpdate::Value(Arc::clone(latest)));
				} else if let Some(error) = &entry.last_error {
					let _ = sender.unbounded_send(SharedUpdate::Err(error.clone()));
				}
				entry.listeners.insert(listener_id, sender);
				None
			} else {
				let args = make_args()?;
				let (sub_id, updates) = self.subscribe(query, args);
				let (abort, registration) = AbortHandle::new_pair();
				let mut listeners = HashMap::new();
				listeners.insert(listener_id, sender);
				shared.insert(
					key.clone(),
					SharedSub {
						sub_id,
						shadow: None,
						latest: None,
						last_error: None,
						listeners,
						initial_waiters: Vec::new(),
						abort,
					},
				);
				Some((sub_id, updates, registration))
			}
		};

		if let Some((sub_id, updates, registration)) = spawn {
			let inner = Arc::clone(&self.inner);
			let pump_key = key.clone();
			Executor::spawn_local(async move {
				let _ = Abortable::new(pump_shared(inner, pump_key, sub_id, updates), registration)
					.await;
			});
		}

		Some((
			SharedSubscription {
				inner: Arc::clone(&self.inner),
				key,
				listener_id,
			},
			receiver,
		))
	}

	/// Resolves with the current or first server value for `(query, canonical)`
	/// over the live subscription, piggybacking on an existing [`SharedSub`]
	/// when one is already mounted without re-serializing `make_args`.
	pub(crate) async fn await_shared_initial_keyed(
		&self,
		query: &'static str,
		canonical: String,
		make_args: impl FnOnce() -> Result<Value, serde_json::Error>,
	) -> Result<Arc<SharedValue>, FnError> {
		let key = (query, canonical);

		let waiter = {
			let mut shared = self.inner.shared_subs();
			if let Some(entry) = shared.get_mut(&key) {
				if let Some(latest) = &entry.latest {
					return Ok(Arc::clone(latest));
				}
				if let Some(error) = &entry.last_error {
					return Err(fn_error(error.clone()));
				}
				let (tx, rx) = oneshot::channel();
				entry.initial_waiters.push(tx);
				Some(rx)
			} else {
				None
			}
		};

		if let Some(rx) = waiter {
			return match rx.await {
				Ok(Ok(value)) => Ok(value),
				Ok(Err(error)) => Err(fn_error(error)),
				Err(_) => Err(FnError::Network(
					"the live subscription closed before answering".to_owned(),
				)),
			};
		}

		let args = make_args()
			.map_err(|error| FnError::Invalid(format!("the arguments aren't JSON: {error}")))?;
		let mut args = Some(args);
		let (_guard, mut updates) = self
			.subscribe_shared_with_key(query, key.1, move || args.take())
			.expect("args is always present");
		match updates.next().await {
			Some(SharedUpdate::Value(value)) => Ok(value),
			Some(SharedUpdate::Err(error)) => Err(fn_error(error)),
			None => Err(FnError::Network(
				"the live subscription closed before answering".to_owned(),
			)),
		}
	}

	/// Opens the stream `name` with `args`, letting the app hold up to
	/// `window` items it hasn't taken yet: the server sends no more until
	/// the app takes some. A resumable stream opens again from its last
	/// item's cursor when the connection comes back; any other ends as
	/// interrupted. Dropping the returned stream cancels it.
	pub fn stream(&self, name: &str, args: Value, window: u32, resumable: bool) -> LiveStream {
		let id = self.inner.next_id.fetch_add(1, Ordering::Relaxed);
		let (sender, receiver) = mpsc::unbounded();
		let window = window.max(1);
		let counts = Arc::new(StreamCounts::new(
			window,
			Arc::clone(&self.inner.ewma_rtt_ms),
		));
		self.inner.streams().insert(
			id,
			OpenStream {
				name: name.to_owned(),
				args,
				resumable,
				window,
				cursor: None,
				opened: false,
				counts: Arc::clone(&counts),
				sender,
			},
		);
		let _ = self.inner.commands.unbounded_send(Command::Stream(id));
		LiveStream {
			id,
			receiver,
			counts,
			commands: self.inner.commands.clone(),
			inner: Arc::downgrade(&self.inner),
			ended: false,
		}
	}

	/// Joins a channel, with the presence this connection shows.
	///
	/// The returned key names the join instance; the receiver yields who is
	/// there and what they send. Call [`leave`](Self::leave) to stop.
	#[expect(
		clippy::needless_pass_by_value,
		reason = "a join reads `join(Chat { channel }, …)`: the arguments are built for it"
	)]
	pub fn join<C: Channel>(
		&self,
		args: C,
		state: Option<C::Presence>,
	) -> (String, UnboundedReceiver<ChannelEvent>) {
		let key = serde_json::to_string(&args).expect("a channel's arguments serialize");
		let (sender, receiver) = mpsc::unbounded();
		let state = serde_json::to_value(state.unwrap_or_default()).unwrap_or(Value::Null);
		self.inner.channels().insert(
			key.clone(),
			JoinedChannel {
				name: C::NAME.to_owned(),
				args: serde_json::to_value(&args).unwrap_or(Value::Null),
				state,
				sender,
			},
		);
		let _ = self
			.inner
			.commands
			.unbounded_send(Command::Join(key.clone()));
		(key, receiver)
	}

	/// Leaves the channel instance `key`.
	pub fn leave(&self, key: &str) {
		self.inner.channels().remove(key);
		let _ = self
			.inner
			.commands
			.unbounded_send(Command::Leave(key.to_owned()));
	}

	/// Sends `message` to everyone else in the channel instance `key`.
	pub fn signal<C: Channel>(&self, key: &str, message: &C::Message) {
		let Ok(message) = serde_json::to_value(message) else {
			return;
		};
		let _ = self
			.inner
			.commands
			.unbounded_send(Command::Signal(key.to_owned(), message));
	}

	/// Runs a mutation over the socket, with its idempotency key. It
	/// resolves once the connection has applied the transition that
	/// includes its writes, so every live query on screen already shows
	/// them. While the connection is down it waits, in order, and goes out
	/// when it comes back.
	///
	/// # Errors
	///
	/// The operation's failure, classified like any other call's.
	pub fn mutate(
		&self,
		name: &'static str,
		args: Value,
		key: Option<String>,
	) -> impl Future<Output = Result<Value, FnError>> + 'static {
		self.mutate_with_seen_state(name, args, key, None)
	}

	/// Runs a mutation over the socket while tagging it with an optional
	/// causal `seen_state` token (such as an entity revision or `ETag`). If an
	/// [`OfflinePrecondition`] is installed on this client and rejects the
	/// token on reconnect, the stale mutation is skipped with `409 Conflict`
	/// instead of overwriting newer server state.
	///
	/// # Errors
	///
	/// The operation's failure, classified like any other call's.
	pub fn mutate_with_seen_state(
		&self,
		name: &'static str,
		args: Value,
		key: Option<String>,
		seen_state: Option<String>,
	) -> impl Future<Output = Result<Value, FnError>> + 'static {
		let id = self.inner.next_id.fetch_add(1, Ordering::Relaxed);
		let (sender, receiver) = oneshot::channel();
		self.inner.pending().insert(id, sender);
		let mut mutation = PendingMutation {
			name: name.to_owned(),
			args,
			key,
			as_identity: current_stamp(&self.inner),
			seen_state,
			attempted: false,
			sent: false,
			estimated_bytes: 0,
		};
		mutation.estimated_bytes = mutation_bytes(&mutation);
		self.inner.mutations().insert(id, mutation);
		self.inner.enqueue(id);
		let _ = self.inner.commands.unbounded_send(Command::Mutate(id));
		answer(receiver)
	}

	/// Runs an action over the connection. Like [`mutate`](Self::mutate),
	/// it resolves once the writes of the mutations it ran are on screen.
	/// An action is never sent twice: when the connection drops before it
	/// answers, it fails with [`FnError::Network`], and may or may not have
	/// run.
	///
	/// # Errors
	///
	/// The operation's failure, classified like any other call's.
	pub fn act(
		&self,
		name: &'static str,
		args: Value,
	) -> impl Future<Output = Result<Value, FnError>> + 'static {
		let id = self.inner.next_id.fetch_add(1, Ordering::Relaxed);
		let (sender, receiver) = oneshot::channel();
		self.inner.pending().insert(id, sender);
		let mut action = PendingAction {
			name: name.to_owned(),
			args,
			as_identity: current_stamp(&self.inner),
			seen_state: None,
			sent: false,
			estimated_bytes: 0,
		};
		action.estimated_bytes = action_bytes(&action);
		self.inner.actions().insert(id, action);
		self.inner.enqueue(id);
		let _ = self.inner.commands.unbounded_send(Command::Act(id));
		answer(receiver)
	}
}

/// A stream's items as they arrive, granting the server room for more as
/// they are taken. Dropping it cancels the stream.
pub struct LiveStream {
	id: u32,
	receiver: UnboundedReceiver<StreamEvent>,
	counts: Arc<StreamCounts>,
	commands: UnboundedSender<Command>,
	inner: std::sync::Weak<Inner>,
	ended: bool,
}

impl LiveStream {
	/// The stream's id on the connection.
	#[must_use]
	pub fn id(&self) -> u32 {
		self.id
	}

	/// Current effective credit window for this stream (may grow or shrink
	/// dynamically based on link RTT and consumer buffer depth).
	#[must_use]
	pub fn window(&self) -> u32 {
		self.counts.window.load(Ordering::Relaxed)
	}
}

impl Stream for LiveStream {
	type Item = StreamEvent;

	fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<StreamEvent>> {
		let polled = self.receiver.poll_next_unpin(cx);

		match &polled {
			Poll::Ready(Some(StreamEvent::Item(_))) => {
				let grant = self.counts.on_item_taken();
				if grant > 0 {
					let _ = self
						.commands
						.unbounded_send(Command::Credit(self.id, grant));
				}
			}
			Poll::Ready(Some(StreamEvent::End(_)) | None) => self.ended = true,
			Poll::Pending => {}
		}

		polled
	}
}

impl Drop for LiveStream {
	fn drop(&mut self) {
		if self.ended {
			return;
		}

		if let Some(inner) = self.inner.upgrade() {
			inner.streams().remove(&self.id);
		}

		let _ = self.commands.unbounded_send(Command::Cancel(self.id));
	}
}

/// A call's answer, classified like any other call's.
async fn answer(receiver: oneshot::Receiver<Result<Value, WireError>>) -> Result<Value, FnError> {
	match receiver.await {
		Ok(Ok(value)) => Ok(value),
		Ok(Err(error)) => Err(fn_error(error)),
		Err(_) => Err(FnError::Network("the live connection closed".to_owned())),
	}
}

/// A frame's failure, classified like any other call's.
pub(crate) fn fn_error(error: WireError) -> FnError {
	if let Some(code) = error.code {
		return FnError::Refused {
			status: error.status,
			code,
			message: error.message,
			retry_after: error.retry_after.map(Duration::from_secs),
		};
	}

	match error.status {
		0 => FnError::Network(error.message),
		400 => FnError::Invalid(error.message),
		_ => FnError::Server(error.message),
	}
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
	mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Inner {
	fn subscribers(&self) -> MutexGuard<'_, HashMap<u32, Subscriber>> {
		lock(&self.subscribers)
	}

	fn shared_subs(&self) -> MutexGuard<'_, HashMap<(&'static str, String), SharedSub>> {
		lock(&self.shared_subs)
	}

	fn pending(&self) -> MutexGuard<'_, HashMap<u32, oneshot::Sender<Result<Value, WireError>>>> {
		lock(&self.pending)
	}

	fn mutations(&self) -> MutexGuard<'_, HashMap<u32, PendingMutation>> {
		lock(&self.mutations)
	}

	fn channels(&self) -> MutexGuard<'_, HashMap<String, JoinedChannel>> {
		lock(&self.channels)
	}

	fn actions(&self) -> MutexGuard<'_, HashMap<u32, PendingAction>> {
		lock(&self.actions)
	}

	fn queue(&self) -> MutexGuard<'_, VecDeque<u32>> {
		lock(&self.queue)
	}

	fn streams(&self) -> MutexGuard<'_, HashMap<u32, OpenStream>> {
		lock(&self.streams)
	}

	fn waiting(&self) -> MutexGuard<'_, Vec<Waiting>> {
		lock(&self.waiting)
	}

	fn status(&self) -> MutexGuard<'_, LiveStatus> {
		lock(&self.status)
	}

	fn watchers(&self) -> MutexGuard<'_, Vec<UnboundedSender<LiveStatus>>> {
		lock(&self.watchers)
	}

	fn has_in_flight_calls(&self) -> bool {
		!self.pending().is_empty() || !self.waiting().is_empty()
	}

	/// Whether an at-most-once action is currently in flight or a non-resumable
	/// stream is open on the active connection. Make-before-break route
	/// upgrades defer cutover until this returns `false`.
	fn has_blocking_upgrade_work(&self) -> bool {
		self.actions().values().any(|action| action.sent)
			|| self.streams().values().any(|stream| !stream.resumable)
	}

	/// Updates the exponentially-weighted smoothed RTT (`alpha = 1/4`, clamped
	/// to `>= 1 ms` once observed).
	fn record_rtt_ms(&self, sample_ms: u64) {
		let sample = sample_ms.max(1);
		let _ = self
			.ewma_rtt_ms
			.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |prev| {
				Some(if prev == 0 {
					sample
				} else {
					(prev.saturating_mul(3).saturating_add(sample) / 4).max(1)
				})
			});
	}

	/// Changes the status, and tells whoever watches it.
	fn update_status(&self, change: impl FnOnce(&mut LiveStatus)) {
		let status = {
			let mut status = self.status();
			let before = *status;
			change(&mut status);

			if *status == before {
				return;
			}

			*status
		};

		self.watchers()
			.retain(|watcher| watcher.unbounded_send(status).is_ok());
	}

	fn set_state(&self, state: LiveState) {
		self.update_status(|status| status.state = state);
	}

	/// Puts a dispatched call at the back of the queue, evicting oldest calls
	/// if the queue exceeds [`MAX_OFFLINE_QUEUE_CALLS`] or
	/// [`MAX_OFFLINE_QUEUE_BYTES`].
	fn enqueue(&self, id: u32) {
		self.queue().push_back(id);
		self.enforce_queue_limits();
		self.queue_changed(None);
	}

	/// Evicts oldest queued calls when the in-memory queue exceeds the
	/// configured count or approximate byte limit, failing evicted callers
	/// immediately with `507` (`offline_queue_full`).
	fn enforce_queue_limits(&self) {
		let evicted: Vec<u32> = {
			let mut queue = self.queue();
			let mut mutations = self.mutations();
			let mut actions = self.actions();
			let mut total_bytes: usize = queue
				.iter()
				.map(|id| {
					mutations
						.get(id)
						.map(|mutation| mutation.estimated_bytes)
						.or_else(|| actions.get(id).map(|action| action.estimated_bytes))
						.unwrap_or(0)
				})
				.sum();

			let mut evicted = Vec::new();
			while queue.len() > MAX_OFFLINE_QUEUE_CALLS || total_bytes > MAX_OFFLINE_QUEUE_BYTES {
				let Some(id) = queue.pop_front() else {
					break;
				};
				let size = mutations
					.remove(&id)
					.map(|mutation| mutation.estimated_bytes)
					.or_else(|| actions.remove(&id).map(|action| action.estimated_bytes))
					.unwrap_or(0);
				total_bytes = total_bytes.saturating_sub(size);
				evicted.push(id);
			}
			evicted
		};

		if evicted.is_empty() {
			return;
		}

		let error = WireError {
			status: 507,
			message: "offline queue limit exceeded; oldest queued call was evicted".to_owned(),
			code: Some("offline_queue_full".to_owned()),
			retry_after: None,
		};
		let mut pending = self.pending();
		for id in evicted {
			if let Some(sender) = pending.remove(&id) {
				let _ = sender.send(Err(error.clone()));
			}
		}
	}

	/// Evaluates the installed [`OfflinePrecondition`] for `id` before
	/// replaying it. Returns `false` if the call was skipped and failed with
	/// `409 Conflict` (`offline_precondition_failed`).
	fn check_precondition(&self, id: u32) -> bool {
		let Some(check) = lock(&self.precondition).clone() else {
			return true;
		};
		let call = {
			let mutations = self.mutations();
			let actions = self.actions();
			snapshot_call(id, &mutations, &actions, true)
		};
		let Some(call) = call else {
			return false;
		};

		if check.allow_replay(&call) {
			return true;
		}

		self.dequeue(id);
		if let Some(sender) = self.pending().remove(&id) {
			let _ = sender.send(Err(WireError {
				status: 409,
				message: "queued offline call skipped because state changed while offline"
					.to_owned(),
				code: Some("offline_precondition_failed".to_owned()),
				retry_after: None,
			}));
		}

		false
	}

	/// Takes a call off the queue, once it has answered or given up.
	fn dequeue(&self, id: u32) {
		let removed = self.mutations().remove(&id).is_some() | self.actions().remove(&id).is_some();

		if removed {
			self.queue().retain(|queued| *queued != id);
			self.queue_changed(None);
		}
	}

	/// Counts the queue for the status, and writes it to the device, with
	/// `done` told once that write has landed.
	fn queue_changed(&self, done: Option<oneshot::Sender<()>>) {
		let queued = self.queue().len();
		self.update_status(|status| status.queued = queued);

		let offline = self
			.offline
			.as_ref()
			.filter(|_| self.restored.load(Ordering::SeqCst));
		let Some(offline) = offline else {
			if let Some(done) = done {
				let _ = done.send(());
			}

			return;
		};
		let calls = self.queued_calls();
		let _ = offline.saves.unbounded_send(Save { calls, done });
	}

	/// What the device keeps: every mutation still waiting, which its
	/// receipt makes safe to send again, and every action never sent.
	fn queued_calls(&self) -> Vec<QueuedCall> {
		let queue: Vec<u32> = self.queue().iter().copied().collect();
		let mutations = self.mutations();
		let actions = self.actions();

		queue
			.iter()
			.filter_map(|id| snapshot_call(*id, &mutations, &actions, false))
			.collect()
	}

	/// Puts what the device kept back on the queue, ahead of anything
	/// dispatched since the app started. Nobody waits for their answers.
	fn restore(&self, mut calls: Vec<QueuedCall>) {
		let _ = enforce_queue_bounds(&mut calls);
		let mut restored = Vec::new();

		for call in calls {
			let id = self.next_id.fetch_add(1, Ordering::Relaxed);
			let estimated_bytes = json_encoded_len(&call).unwrap_or(0);

			match call.kind {
				QueuedKind::Mutation => {
					self.mutations().insert(
						id,
						PendingMutation {
							name: call.name,
							args: call.args,
							key: call.key,
							as_identity: call.as_identity,
							seen_state: call.seen_state,
							attempted: call.attempted,
							sent: false,
							estimated_bytes,
						},
					);
				}
				QueuedKind::Action => {
					self.actions().insert(
						id,
						PendingAction {
							name: call.name,
							args: call.args,
							as_identity: call.as_identity,
							seen_state: call.seen_state,
							sent: false,
							estimated_bytes,
						},
					);
				}
			}

			restored.push(id);
		}

		{
			let mut queue = self.queue();

			for id in restored.into_iter().rev() {
				queue.push_front(id);
			}
		}

		self.enforce_queue_limits();
		// The queue may now be written: it holds both what was kept and
		// what was dispatched since.
		self.restored.store(true, Ordering::SeqCst);
		self.queue_changed(None);
	}

	/// Forgets every result, so each subscription takes a fresh first
	/// value rather than resuming: they were read as somebody else.
	fn forget_results(&self) {
		for subscriber in self.subscribers().values_mut() {
			subscriber.ready = false;
		}

		for shared in self.shared_subs().values_mut() {
			shared.shadow = None;
			shared.latest = None;
			shared.last_error = None;
		}
	}

	/// What a dropped connection leaves: the actions it carried fail, the
	/// mutations go out again on the next one, and the streams that can't
	/// resume end.
	fn disconnected(&self) {
		self.drop_actions();

		for mutation in self.mutations().values_mut() {
			mutation.sent = false;
		}

		let ended: Vec<OpenStream> = {
			let mut streams = self.streams();

			for stream in streams.values_mut() {
				stream.opened = false;
			}

			let ids: Vec<u32> = streams
				.iter()
				.filter(|(_, stream)| !stream.resumable)
				.map(|(id, _)| *id)
				.collect();
			ids.iter().filter_map(|id| streams.remove(id)).collect()
		};

		for stream in ended {
			let _ = stream
				.sender
				.unbounded_send(StreamEvent::End(EndReason::Interrupted));
		}
	}

	/// Fails every action the dropped connection carried: whether it ran
	/// is unknown, and running it again isn't safe.
	fn drop_actions(&self) {
		let sent: Vec<u32> = self
			.actions()
			.iter()
			.filter(|(_, action)| action.sent)
			.map(|(id, _)| *id)
			.collect();

		for id in sent {
			self.dequeue(id);

			if let Some(sender) = self.pending().remove(&id) {
				let _ = sender.send(Err(WireError {
					status: 0,
					message: "the live connection dropped before the action answered; it may or \
					          may not have run"
						.to_owned(),
					code: None,
					retry_after: None,
				}));
			}
		}
	}
}

#[expect(
	clippy::trivially_copy_pass_by_ref,
	reason = "serde's skip_serializing_if passes field references"
)]
fn is_false_ref(value: &bool) -> bool {
	!*value
}

/// Borrowing view matching [`QueuedCall`]'s JSON schema for zero-allocation
/// serialized byte estimation via [`json_encoded_len`].
#[derive(serde::Serialize)]
struct QueuedCallRef<'a> {
	kind: QueuedKind,
	name: &'a str,
	args: &'a Value,
	#[serde(skip_serializing_if = "Option::is_none")]
	key: Option<&'a str>,
	#[serde(skip_serializing_if = "Option::is_none")]
	as_identity: Option<&'a str>,
	#[serde(skip_serializing_if = "Option::is_none")]
	seen_state: Option<&'a str>,
	#[serde(skip_serializing_if = "is_false_ref")]
	attempted: bool,
}

fn mutation_bytes(mutation: &PendingMutation) -> usize {
	json_encoded_len(&QueuedCallRef {
		kind: QueuedKind::Mutation,
		name: &mutation.name,
		args: &mutation.args,
		key: mutation.key.as_deref(),
		as_identity: mutation.as_identity.as_deref(),
		seen_state: mutation.seen_state.as_deref(),
		attempted: mutation.attempted,
	})
	.unwrap_or(0)
}

fn action_bytes(action: &PendingAction) -> usize {
	json_encoded_len(&QueuedCallRef {
		kind: QueuedKind::Action,
		name: &action.name,
		args: &action.args,
		key: None,
		as_identity: action.as_identity.as_deref(),
		seen_state: action.seen_state.as_deref(),
		attempted: action.sent,
	})
	.unwrap_or(0)
}

/// Builds a [`QueuedCall`] snapshot for `id` from `mutations` and `actions`.
/// When `include_sent_actions` is `false`, already-sent actions are omitted
/// because at-most-once actions are never persisted once transmitted.
fn snapshot_call(
	id: u32,
	mutations: &HashMap<u32, PendingMutation>,
	actions: &HashMap<u32, PendingAction>,
	include_sent_actions: bool,
) -> Option<QueuedCall> {
	if let Some(mutation) = mutations.get(&id) {
		return Some(QueuedCall {
			kind: QueuedKind::Mutation,
			name: mutation.name.clone(),
			args: mutation.args.clone(),
			key: mutation.key.clone(),
			as_identity: mutation.as_identity.clone(),
			seen_state: mutation.seen_state.clone(),
			attempted: mutation.attempted,
		});
	}

	actions
		.get(&id)
		.filter(|action| include_sent_actions || !action.sent)
		.map(|action| QueuedCall {
			kind: QueuedKind::Action,
			name: action.name.clone(),
			args: action.args.clone(),
			key: None,
			as_identity: action.as_identity.clone(),
			seen_state: action.seen_state.clone(),
			attempted: action.sent,
		})
}

/// Applies incoming updates for one multiplexed subscription onto its shadow
/// JSON value and fans out the resulting shared value or error to every
/// attached listener and initial-fetch waiter without cloning the JSON tree.
async fn pump_shared(
	inner: Arc<Inner>,
	key: (&'static str, String),
	sub_id: u32,
	mut updates: UnboundedReceiver<Update>,
) {
	while let Some(update) = updates.next().await {
		let mut shared = inner.shared_subs();
		let Some(entry) = shared.get_mut(&key) else {
			break;
		};

		if entry.sub_id != sub_id {
			break;
		}

		let fanned = match update {
			Update::Ok(value) => {
				let value = Arc::new(value);
				let wrapped = Arc::new(SharedValue::new(Arc::clone(&value)));
				entry.shadow = Some(value);
				entry.latest = Some(Arc::clone(&wrapped));
				entry.last_error = None;
				for waiter in entry.initial_waiters.drain(..) {
					let _ = waiter.send(Ok(Arc::clone(&wrapped)));
				}
				Some(SharedUpdate::Value(wrapped))
			}
			Update::Patch(patch) => {
				// Release `latest`'s reference to `shadow` before `Arc::make_mut`
				// so steady-state patches mutate the shadow JSON tree in place.
				entry.latest = None;
				if let Some(shadow) = &mut entry.shadow {
					apply(Arc::make_mut(shadow), &Update::Patch(patch));
					let wrapped = Arc::new(SharedValue::new(Arc::clone(shadow)));
					entry.latest = Some(Arc::clone(&wrapped));
					entry.last_error = None;
					for waiter in entry.initial_waiters.drain(..) {
						let _ = waiter.send(Ok(Arc::clone(&wrapped)));
					}
					Some(SharedUpdate::Value(wrapped))
				} else {
					None
				}
			}
			Update::Err(error) => {
				entry.last_error = Some(error.clone());
				for waiter in entry.initial_waiters.drain(..) {
					let _ = waiter.send(Err(error.clone()));
				}
				Some(SharedUpdate::Err(error))
			}
		};

		if let Some(update) = fanned {
			entry
				.listeners
				.retain(|_, sender| sender.unbounded_send(update.clone()).is_ok());
		}
	}
}

/// Writes each change of the queue to the device, in order, skipping to
/// the newest when several wait.
async fn save_queue(store: Arc<dyn QueueStore>, mut saves: UnboundedReceiver<Save>) {
	while let Some(mut save) = saves.next().await {
		let mut done = Vec::new();

		while let Ok(newer) = saves.try_recv() {
			done.extend(save.done.take());
			save = newer;
		}

		done.extend(save.done.take());
		store.save(save.calls).await;

		for done in done {
			let _ = done.send(());
		}
	}
}

fn next_client_transfer_id() -> u32 {
	static NEXT: AtomicU32 = AtomicU32::new(1);
	NEXT.fetch_add(1, Ordering::Relaxed).max(1)
}

async fn send(
	inner: &Inner,
	connection: &dyn Connection,
	tx_schema_cache: &Mutex<leptoskit_wire::SchemaCache>,
	frame: &ClientFrame,
) -> bool {
	if connection.is_wire() {
		let encoded = {
			let mut cache = lock(tx_schema_cache);
			encode_wire_frame_cached(&mut cache, frame)
		};
		let Ok(bytes) = encoded else {
			return false;
		};
		for chunk in chunk_binary_frame(next_client_transfer_id(), &bytes, WS_CHUNK_BYTES) {
			let len = u64::try_from(chunk.len()).unwrap_or(u64::MAX);
			if connection.send_binary(chunk).await.is_err() {
				return false;
			}
			inner.tx_bytes.fetch_add(len, Ordering::Relaxed);
		}
		return true;
	}

	let Ok(text) = serde_json::to_string(frame) else {
		return false;
	};
	let len = u64::try_from(text.len()).unwrap_or(u64::MAX);
	if connection.send(text).await.is_ok() {
		inner.tx_bytes.fetch_add(len, Ordering::Relaxed);
		true
	} else {
		false
	}
}

async fn send_frames(
	inner: &Inner,
	connection: &dyn Connection,
	tx_schema_cache: &Mutex<leptoskit_wire::SchemaCache>,
	frames: &[ClientFrame],
) -> bool {
	if frames.is_empty() {
		return true;
	}

	if frames.len() == 1 || connection.is_wire() {
		for frame in frames {
			if !send(inner, connection, tx_schema_cache, frame).await {
				return false;
			}
		}
		return true;
	}

	let mut texts = Vec::with_capacity(frames.len());
	let mut total_bytes = 0_u64;
	for frame in frames {
		let Ok(text) = serde_json::to_string(frame) else {
			return false;
		};
		total_bytes = total_bytes.saturating_add(u64::try_from(text.len()).unwrap_or(u64::MAX));
		texts.push(text);
	}

	match connection.send_batch(texts) {
		Ok(future) => {
			if future.await.is_ok() {
				inner.tx_bytes.fetch_add(total_bytes, Ordering::Relaxed);
				true
			} else {
				false
			}
		}
		Err(texts) => {
			for text in texts {
				let len = u64::try_from(text.len()).unwrap_or(u64::MAX);
				if connection.send(text).await.is_err() {
					return false;
				}
				inner.tx_bytes.fetch_add(len, Ordering::Relaxed);
			}

			true
		}
	}
}

/// What re-authenticating an open connection did.
enum Reauthenticated {
	/// Nothing needed, or the token went out on it.
	InPlace,
	/// The identity is a cookie's, or nobody's: connect again.
	Reconnect,
	/// The connection closed.
	Closed,
}

/// Why an established connection exited [`connected`].
enum DisconnectReason {
	/// Connection closed or timed out after being up for `uptime_ms`.
	Lost { uptime_ms: u64 },
	/// Server asked for an orderly reconnect after `after_ms`.
	ServerReconnect { after_ms: u64 },
	/// Re-authentication needs an immediate fresh handshake.
	Immediate,
	/// A wake/resume replacement socket connected first; adopt it directly.
	Replaced(Box<dyn Connection>),
	/// A higher-ranked route connected make-before-break with no blocking
	/// actions or non-resumable streams; commit and adopt it directly.
	Upgraded(Box<dyn Connection>),
	/// The client command channel closed.
	Shutdown,
}

/// What [`dispatch_inner`] observed on a server frame so [`connected`] can
/// update heartbeat and drain state synchronously.
enum DispatchEvent {
	Welcome { heartbeat_seconds: u64 },
	Reconnect { after_ms: u64 },
	RefreshCredentials { refused: bool },
	Other,
}

/// Waits until the connection has something to do, on a host without a
/// timer, and returns `false` once the client is gone.
///
/// On a host without a timer, the socket opens only once it has something
/// to do: a call, a subscription, or a channel, or
/// calls the offline queue kept. An app that never goes live, such as one
/// that only signs in, never connects. Until then, a change of identity has
/// nothing to update: the handshake reads the current one.
async fn wait_for_work(inner: &Inner, commands: &mut Peekable<UnboundedReceiver<Command>>) -> bool {
	if leptoskit_query::has_timer() || !inner.queue().is_empty() {
		return true;
	}

	loop {
		match Pin::new(&mut *commands).peek().await {
			None => return false,
			Some(
				Command::Reauthenticate
				| Command::RefreshCredentials { .. }
				| Command::Reconnect
				| Command::NetworkChanged
				| Command::OnlineChanged(_)
				| Command::FocusChanged(_),
			) => {
				commands.next().await;
			}
			Some(_) => return true,
		}
	}
}

async fn run(inner: Arc<Inner>, commands: UnboundedReceiver<Command>) {
	let mut commands = commands.peekable();

	if let Some(offline) = &inner.offline {
		// Whichever identity the credentials hold keeps only what it
		// dispatched: a restart as somebody else never replays the queue,
		// and restoring rewrites the device's copy to what is kept.
		let stamp = stamp_identity(inner.as_ref()).await;
		restamp_calls(inner.as_ref(), stamp.as_ref());
		let calls = offline
			.store
			.load()
			.await
			.into_iter()
			.filter(|call| call.as_identity.as_deref() == stamp.as_deref())
			.collect();
		inner.restore(calls);
	}

	if !wait_for_work(inner.as_ref(), &mut commands).await {
		return;
	}

	let mut pending_connection: Option<Box<dyn Connection>> = None;
	let mut attempt = 0_u32;

	loop {
		let connection = if let Some(connection) = pending_connection.take() {
			connection
		} else if let Ok(connection) = inner.transport.connect().await {
			connection
		} else {
			if !retry_after(&inner, &mut commands, &mut attempt, None).await {
				return;
			}

			continue;
		};

		// Fresh per-connection LKW schema caches on every new socket, reconnect,
		// wake replacement, and make-before-break upgrade so client and server
		// caches always start synchronized on each WebSocket stream.
		let tx_schema_cache = Mutex::new(leptoskit_wire::SchemaCache::new());

		if !handshake(inner.as_ref(), connection.as_ref(), &tx_schema_cache).await {
			inner.transport.on_active_connection_lost(0);
			inner.disconnected();

			if !retry_after(&inner, &mut commands, &mut attempt, None).await {
				return;
			}

			continue;
		}

		inner.set_state(LiveState::Live {
			version: inner.version.load(Ordering::Relaxed),
		});

		match connected(&inner, connection.as_ref(), tx_schema_cache, &mut commands).await {
			DisconnectReason::Shutdown => {
				inner.disconnected();
				return;
			}
			DisconnectReason::Immediate => {
				inner.disconnected();
				attempt = 0;
				inner.set_state(LiveState::Connecting);
			}
			DisconnectReason::Replaced(replacement) => {
				inner.disconnected();
				attempt = 0;
				inner.set_state(LiveState::Connecting);
				pending_connection = Some(replacement);
			}
			DisconnectReason::Upgraded(upgraded) => {
				inner.transport.commit_upgrade();
				inner.disconnected();
				attempt = 0;
				inner.set_state(LiveState::Connecting);
				pending_connection = Some(upgraded);
			}
			DisconnectReason::ServerReconnect { after_ms } => {
				inner.disconnected();
				attempt = 0;
				if after_ms == 0 {
					inner.set_state(LiveState::Connecting);
				} else if !retry_after(&inner, &mut commands, &mut attempt, Some(after_ms)).await {
					return;
				}
			}
			DisconnectReason::Lost { uptime_ms } => {
				inner.transport.on_active_connection_lost(uptime_ms);
				inner.disconnected();
				if uptime_ms >= BACKOFF_RESET_AFTER_MS {
					attempt = 0;
				}

				if !retry_after(&inner, &mut commands, &mut attempt, None).await {
					return;
				}
			}
		}
	}
}

struct ConnectedState {
	connected_at: MonotonicInstant,
	last_inbound: MonotonicInstant,
	/// Heartbeat interval announced by `ServerFrame::Welcome`, in milliseconds.
	/// `None` until `Welcome` arrives with `heartbeat_seconds > 0`.
	heartbeat_interval_ms: Option<u64>,
	/// Timestamp of the currently in-flight client `Ping`, if any.
	ping_sent_at: Option<MonotonicInstant>,
	/// Whether the in-flight `Ping` is an active probe (`ACTIVE_PROBE_TIMEOUT_MS`)
	/// rather than a relaxed idle heartbeat (`PING_TIMEOUT_MS`).
	active_probe: bool,
	/// Timestamp when a wake/resume probe started waiting `RESUME_REPLACEMENT_AFTER_MS`
	/// before racing a replacement connection.
	race_at: Option<MonotonicInstant>,
	/// Replacement socket attempt racing alongside a silent open socket.
	replacement: Option<BoxFuture<'static, Result<Box<dyn Connection>, String>>>,
	/// Background make-before-break dial of a higher-ranked route. Never
	/// cleared by normal inbound traffic on the fallback socket.
	upgrade: Option<BoxFuture<'static, Result<Box<dyn Connection>, String>>>,
	/// Upgraded higher-ranked connection waiting for in-flight actions or
	/// non-resumable streams to complete before cutover.
	upgrade_ready: Option<Box<dyn Connection>>,
	/// Timestamp when an unanswered mutation or action began waiting for a server reply.
	unanswered_since: Option<MonotonicInstant>,
	/// Per-connection outbound LKW schema cache (synchronized with server's rx cache).
	tx_schema_cache: Mutex<leptoskit_wire::SchemaCache>,
	/// Per-connection inbound LKW schema cache (synchronized with server's tx cache).
	rx_schema_cache: leptoskit_wire::SchemaCache,
	/// Per-connection chunk reassembler for inbound text and binary frames.
	reassembler: FrameReassembler,
}

impl ConnectedState {
	fn new(has_in_flight: bool, tx_schema_cache: Mutex<leptoskit_wire::SchemaCache>) -> Self {
		let now = MonotonicInstant::now();
		Self {
			connected_at: now,
			last_inbound: now,
			heartbeat_interval_ms: None,
			ping_sent_at: None,
			active_probe: false,
			race_at: None,
			replacement: None,
			upgrade: None,
			upgrade_ready: None,
			unanswered_since: has_in_flight.then_some(now),
			tx_schema_cache,
			rx_schema_cache: leptoskit_wire::SchemaCache::new(),
			reassembler: FrameReassembler::new(),
		}
	}

	fn lost(&self) -> DisconnectReason {
		DisconnectReason::Lost {
			uptime_ms: self.connected_at.elapsed_ms(),
		}
	}

	fn on_inbound(&mut self, inner: &Inner, has_in_flight: bool) {
		let now = MonotonicInstant::now();
		if let Some(sent_at) = self.ping_sent_at {
			inner.record_rtt_ms(sent_at.elapsed_ms().max(1));
		}
		self.last_inbound = now;
		self.ping_sent_at = None;
		self.active_probe = false;
		self.race_at = None;
		self.replacement = None;
		self.unanswered_since = has_in_flight.then_some(now);
	}

	/// Smallest remaining duration until the next liveness or route-upgrade
	/// deadline, if any.
	fn next_wait(&self, transport: &dyn Transport) -> Option<Duration> {
		let mut min_ms: Option<u64> = None;
		let mut consider = |remaining: u64| {
			min_ms = Some(min_ms.map_or(remaining, |current| current.min(remaining)));
		};

		if let Some(sent_at) = self.ping_sent_at {
			let limit = if self.active_probe {
				ACTIVE_PROBE_TIMEOUT_MS
			} else {
				PING_TIMEOUT_MS
			};
			consider(limit.saturating_sub(sent_at.elapsed_ms()));
		}

		if let Some(race_at) = self.race_at
			&& self.replacement.is_none()
		{
			consider(RESUME_REPLACEMENT_AFTER_MS.saturating_sub(race_at.elapsed_ms()));
		}

		if self.heartbeat_interval_ms.is_some() && self.ping_sent_at.is_none() {
			if let Some(since) = self.unanswered_since {
				consider(UNANSWERED_REQUEST_PROBE_MS.saturating_sub(since.elapsed_ms()));
			}

			if let Some(interval_ms) = self.heartbeat_interval_ms {
				consider(interval_ms.saturating_sub(self.last_inbound.elapsed_ms()));
			}
		}

		if self.upgrade.is_none()
			&& self.upgrade_ready.is_none()
			&& let Some(delay) = transport.upgrade_probe_delay()
		{
			consider(u64::try_from(delay.as_millis()).unwrap_or(u64::MAX));
		}

		min_ms.map(Duration::from_millis)
	}
}

enum ConnectedEvent {
	Frame(Result<Option<WireMessage>, String>),
	Command(Option<Command>),
	Replacement(Result<Box<dyn Connection>, String>),
	Upgrade(Result<Box<dyn Connection>, String>),
	Timer(Result<(), SleepError>),
}

/// Sends an active probe ping on `connection`, optionally scheduling a
/// replacement socket race after [`RESUME_REPLACEMENT_AFTER_MS`].
async fn start_probe(
	inner: &Inner,
	connection: &dyn Connection,
	state: &mut ConnectedState,
	race_replacement: bool,
) -> bool {
	let now = MonotonicInstant::now();
	if state.ping_sent_at.is_none() {
		if !send(
			inner,
			connection,
			&state.tx_schema_cache,
			&ClientFrame::Ping,
		)
		.await
		{
			return false;
		}
		state.ping_sent_at = Some(now);
	}
	state.active_probe = true;
	if race_replacement && state.replacement.is_none() && state.race_at.is_none() {
		state.race_at = Some(now);
	}
	true
}

/// Evaluates every due liveness and route-upgrade deadline after a timer fires.
async fn handle_timer_tick(
	inner: &Inner,
	connection: &dyn Connection,
	state: &mut ConnectedState,
) -> Option<DisconnectReason> {
	if let Some(sent_at) = state.ping_sent_at {
		let limit = if state.active_probe {
			ACTIVE_PROBE_TIMEOUT_MS
		} else {
			PING_TIMEOUT_MS
		};
		if sent_at.elapsed_ms() >= limit {
			return Some(state.lost());
		}
	}

	if let Some(race_at) = state.race_at
		&& state.replacement.is_none()
		&& race_at.elapsed_ms() >= RESUME_REPLACEMENT_AFTER_MS
	{
		state.race_at = None;
		state.replacement = Some(inner.transport.connect());
	}

	if state.upgrade.is_none()
		&& state.upgrade_ready.is_none()
		&& inner
			.transport
			.upgrade_probe_delay()
			.is_some_and(|delay| delay.is_zero())
	{
		state.upgrade = inner.transport.probe_better_route();
	}

	if state.heartbeat_interval_ms.is_some()
		&& state.ping_sent_at.is_none()
		&& let Some(since) = state.unanswered_since
	{
		if inner.has_in_flight_calls() {
			if since.elapsed_ms() >= UNANSWERED_REQUEST_PROBE_MS
				&& !start_probe(inner, connection, state, false).await
			{
				return Some(state.lost());
			}
		} else {
			state.unanswered_since = None;
		}
	}

	if let Some(interval_ms) = state.heartbeat_interval_ms
		&& state.ping_sent_at.is_none()
		&& state.last_inbound.elapsed_ms() >= interval_ms
	{
		if !send(
			inner,
			connection,
			&state.tx_schema_cache,
			&ClientFrame::Ping,
		)
		.await
		{
			return Some(state.lost());
		}
		state.ping_sent_at = Some(MonotonicInstant::now());
		state.active_probe = false;
	}

	None
}

/// Handles `AuthStatus { refused, expiring }` by attempting credential renewal
/// before dropping pending mutations/actions or the offline queue. Only when
/// renewal fails (or no credentials provider is configured) does `refused`
/// wipe the queue and fail callers with `401`.
async fn refresh_credentials(
	inner: &Inner,
	connection: &dyn Connection,
	state: &ConnectedState,
	refused: bool,
) -> Option<DisconnectReason> {
	let sent = lock(&inner.authorization).clone();
	let renewed = match &inner.credentials {
		Some(credentials) => credentials.refused(sent).await.unwrap_or(false),
		None => false,
	};

	if renewed {
		inner.reauthenticate.store(true, Ordering::SeqCst);
		match read_as_new_identity(inner, connection, &state.tx_schema_cache, true).await {
			Reauthenticated::InPlace => {
				if refused {
					for mutation in inner.mutations().values_mut() {
						mutation.sent = false;
					}
					let mut replay = Vec::new();
					collect_resend_calls(inner, &mut replay).await;
					if !send_frames(inner, connection, &state.tx_schema_cache, &replay).await {
						return Some(state.lost());
					}
				}
				None
			}
			Reauthenticated::Reconnect => Some(DisconnectReason::Immediate),
			Reauthenticated::Closed => Some(state.lost()),
		}
	} else {
		if refused {
			refuse(inner, true);
		}
		refused.then(|| state.lost())
	}
}

/// Handles one command arriving while connected, coalescing adjacent sendable
/// commands into one batch for SSE transports.
async fn handle_connected_command(
	inner: &Inner,
	connection: &dyn Connection,
	commands: &mut Peekable<UnboundedReceiver<Command>>,
	state: &mut ConnectedState,
	queued_command: &mut Option<Command>,
	active_sleep: &mut Option<BoxFuture<'static, Result<(), SleepError>>>,
	command: Command,
) -> Option<DisconnectReason> {
	match command {
		Command::Reconnect => Some(state.lost()),
		Command::Probe { race_replacement } => {
			*active_sleep = None;
			(!start_probe(inner, connection, state, race_replacement).await).then(|| state.lost())
		}
		Command::NetworkChanged => {
			inner.transport.on_network_change();
			*active_sleep = None;
			if state.upgrade.is_none() && state.upgrade_ready.is_none() {
				state.upgrade = inner.transport.probe_better_route();
			}
			(!start_probe(inner, connection, state, true).await).then(|| state.lost())
		}
		Command::FlushOfflineQueue => {
			let mut replay = Vec::new();
			collect_resend_calls(inner, &mut replay).await;
			if replay.is_empty() {
				return None;
			}
			if !send_frames(inner, connection, &state.tx_schema_cache, &replay).await {
				return Some(state.lost());
			}
			if state.unanswered_since.is_none() {
				state.unanswered_since = Some(MonotonicInstant::now());
				*active_sleep = None;
			}
			None
		}
		Command::OnlineChanged(online) => {
			// Online transitions wake & race a replacement socket if the
			// current socket is silent; offline transitions probe rather than
			// blindly severing a healthy VPN/loopback socket.
			if online {
				inner.transport.on_network_change();
			}
			*active_sleep = None;
			(!start_probe(inner, connection, state, online).await).then(|| state.lost())
		}
		Command::FocusChanged(true) => {
			*active_sleep = None;
			(!start_probe(inner, connection, state, true).await).then(|| state.lost())
		}
		Command::FocusChanged(false) => None,
		Command::RefreshCredentials { refused } => {
			refresh_credentials(inner, connection, state, refused).await
		}
		Command::Reauthenticate => {
			match read_as_new_identity(inner, connection, &state.tx_schema_cache, false).await {
				Reauthenticated::InPlace => None,
				Reauthenticated::Reconnect => Some(DisconnectReason::Immediate),
				Reauthenticated::Closed => Some(state.lost()),
			}
		}
		command => {
			let (ok, sent_call) = send_command_batch(
				inner,
				connection,
				&state.tx_schema_cache,
				commands,
				queued_command,
				command,
			)
			.await;
			if !ok {
				return Some(state.lost());
			}
			if sent_call && state.unanswered_since.is_none() {
				state.unanswered_since = Some(MonotonicInstant::now());
				*active_sleep = None;
			}
			if !inner.has_blocking_upgrade_work()
				&& let Some(upgraded) = state.upgrade_ready.take()
			{
				return Some(DisconnectReason::Upgraded(upgraded));
			}
			None
		}
	}
}

/// Converts `first` plus any immediately ready sendable commands into a wire
/// batch and sends it. Returns `(send_ok, sent_mutation_or_action)`.
async fn send_command_batch(
	inner: &Inner,
	connection: &dyn Connection,
	tx_schema_cache: &Mutex<leptoskit_wire::SchemaCache>,
	commands: &mut Peekable<UnboundedReceiver<Command>>,
	queued_command: &mut Option<Command>,
	first: Command,
) -> (bool, bool) {
	let mut batch = Vec::new();
	let mut sent_call = matches!(first, Command::Mutate(_) | Command::Act(_));
	if let Some(frame) = command_to_frame(inner, first).await {
		batch.push(frame);
	}

	while batch.len() < SSE_BATCH_MAX_FRAMES {
		match commands.get_mut().try_recv() {
			Ok(next_cmd) if is_sendable_command(&next_cmd) => {
				if matches!(next_cmd, Command::Mutate(_) | Command::Act(_)) {
					sent_call = true;
				}
				if let Some(frame) = command_to_frame(inner, next_cmd).await {
					batch.push(frame);
				}
			}
			Ok(control) => {
				*queued_command = Some(control);
				break;
			}
			Err(_) => break,
		}
	}

	(
		send_frames(inner, connection, tx_schema_cache, &batch).await,
		sent_call,
	)
}

/// Drives an established connection until it closes, times out, drains, is
/// replaced by a faster wake/resume socket, upgrades make-before-break, or
/// needs a new identity.
async fn connected(
	inner: &Inner,
	connection: &dyn Connection,
	tx_schema_cache: Mutex<leptoskit_wire::SchemaCache>,
	commands: &mut Peekable<UnboundedReceiver<Command>>,
) -> DisconnectReason {
	let mut state = ConnectedState::new(inner.has_in_flight_calls(), tx_schema_cache);
	let mut next_frame = connection.next_message();
	let mut queued_command: Option<Command> = None;
	let mut timer_available = leptoskit_query::has_timer();
	let mut active_sleep: Option<BoxFuture<'static, Result<(), SleepError>>> = None;

	loop {
		let event = if let Some(command) = queued_command.take() {
			ConnectedEvent::Command(Some(command))
		} else {
			if timer_available
				&& active_sleep.is_none()
				&& let Some(delay) = state.next_wait(inner.transport.as_ref())
			{
				active_sleep = Some(leptoskit_query::try_sleep(delay));
			}

			futures::future::poll_fn(|cx| {
				if let Poll::Ready(frame) = next_frame.as_mut().poll(cx) {
					return Poll::Ready(ConnectedEvent::Frame(frame));
				}

				if let Poll::Ready(command) = Pin::new(&mut *commands).poll_next(cx) {
					return Poll::Ready(ConnectedEvent::Command(command));
				}

				if let Some(replacement) = state.replacement.as_mut()
					&& let Poll::Ready(result) = replacement.as_mut().poll(cx)
				{
					return Poll::Ready(ConnectedEvent::Replacement(result));
				}

				if let Some(upgrade) = state.upgrade.as_mut()
					&& let Poll::Ready(result) = upgrade.as_mut().poll(cx)
				{
					return Poll::Ready(ConnectedEvent::Upgrade(result));
				}

				if let Some(sleep) = active_sleep.as_mut()
					&& let Poll::Ready(result) = sleep.as_mut().poll(cx)
				{
					return Poll::Ready(ConnectedEvent::Timer(result));
				}

				Poll::Pending
			})
			.await
		};

		match event {
			ConnectedEvent::Frame(Ok(Some(message))) => {
				next_frame = connection.next_message();
				state.on_inbound(inner, inner.has_in_flight_calls());
				active_sleep = None;

				let Some(frame) = decode_inbound_message(inner, message, &mut state) else {
					continue;
				};
				let Ok(frame) = frame else {
					return state.lost();
				};

				match dispatch_frame(inner, frame) {
					DispatchEvent::Welcome { heartbeat_seconds } => {
						state.heartbeat_interval_ms = (heartbeat_seconds > 0)
							.then(|| heartbeat_seconds.saturating_mul(1_000));
					}
					DispatchEvent::Reconnect { after_ms } => {
						return DisconnectReason::ServerReconnect { after_ms };
					}
					DispatchEvent::RefreshCredentials { refused } => {
						if let Some(reason) =
							refresh_credentials(inner, connection, &state, refused).await
						{
							return reason;
						}
					}
					DispatchEvent::Other => {}
				}

				if !inner.has_blocking_upgrade_work()
					&& let Some(upgraded) = state.upgrade_ready.take()
				{
					return DisconnectReason::Upgraded(upgraded);
				}
			}
			ConnectedEvent::Frame(_) => {
				if let Some(upgraded) = state.upgrade_ready.take() {
					return DisconnectReason::Upgraded(upgraded);
				}
				return state.lost();
			}
			ConnectedEvent::Replacement(Ok(replacement)) => {
				return DisconnectReason::Replaced(replacement);
			}
			ConnectedEvent::Replacement(Err(_)) => {
				state.replacement = None;
				active_sleep = None;
			}
			ConnectedEvent::Upgrade(Ok(upgraded)) => {
				state.upgrade = None;
				if !inner.has_blocking_upgrade_work() {
					return DisconnectReason::Upgraded(upgraded);
				}
				state.upgrade_ready = Some(upgraded);
			}
			ConnectedEvent::Upgrade(Err(_)) => {
				state.upgrade = None;
				active_sleep = None;
			}
			ConnectedEvent::Timer(Err(_)) => {
				active_sleep = None;
				timer_available = false;
			}
			ConnectedEvent::Timer(Ok(())) => {
				active_sleep = None;
				if let Some(reason) = handle_timer_tick(inner, connection, &mut state).await {
					return reason;
				}
			}
			ConnectedEvent::Command(None) => return DisconnectReason::Shutdown,
			ConnectedEvent::Command(Some(command)) => {
				if let Some(reason) = handle_connected_command(
					inner,
					connection,
					commands,
					&mut state,
					&mut queued_command,
					&mut active_sleep,
					command,
				)
				.await
				{
					return reason;
				}
			}
		}
	}
}

/// Feeds an incoming text or binary message into `state.reassembler` and
/// decodes a complete [`ServerFrame`], recording inbound wire bytes on `inner`
/// and decoding binary frames with `state.rx_schema_cache`.
fn decode_inbound_message(
	inner: &Inner,
	message: WireMessage,
	state: &mut ConnectedState,
) -> Option<Result<ServerFrame, ()>> {
	let rx_len = match &message {
		WireMessage::Text(text) => text.len(),
		WireMessage::Binary(bytes) => bytes.len(),
	};
	inner
		.rx_bytes
		.fetch_add(u64::try_from(rx_len).unwrap_or(u64::MAX), Ordering::Relaxed);

	match message {
		WireMessage::Text(text) => match state.reassembler.push_text(text) {
			Reassembled::Complete(full) => serde_json::from_str(&full).ok().map(Ok),
			Reassembled::Pending => None,
			Reassembled::Invalid(_) => Some(Err(())),
		},
		WireMessage::Binary(bytes) => match state.reassembler.push_binary(bytes) {
			Reassembled::Complete(full) => {
				decode_wire_frame_cached(&mut state.rx_schema_cache, &full)
					.ok()
					.map(Ok)
			}
			Reassembled::Pending => None,
			Reassembled::Invalid(_) => Some(Err(())),
		},
	}
}

fn is_sendable_command(command: &Command) -> bool {
	matches!(
		command,
		Command::Subscribe(_)
			| Command::Unsubscribe(_)
			| Command::Mutate(_)
			| Command::Act(_)
			| Command::Join(_)
			| Command::Leave(_)
			| Command::Signal(_, _)
			| Command::Stream(_)
			| Command::Credit(_, _)
			| Command::Cancel(_)
	)
}

/// Pauses reconnection while the OS/browser reports offline until the network
/// returns or the caller explicitly probes/reconnects.
async fn wait_until_online_or_probe(
	inner: &Inner,
	commands: &mut Peekable<UnboundedReceiver<Command>>,
) -> bool {
	while let Some(command) = commands.next().await {
		match command {
			Command::NetworkChanged | Command::OnlineChanged(true) => {
				inner.transport.on_network_change();
				return true;
			}
			Command::Probe { .. } | Command::FlushOfflineQueue | Command::Reconnect => {
				return true;
			}
			_ => {}
		}
	}

	false
}

/// A failed transport or handshake must wait before reconnecting with equal
/// jitter, pausing when offline and waking immediately on online/focus/probe
/// transitions. On hosts without timers, only a new command triggers another
/// attempt so a missing timer never creates a hot loop.
async fn retry_after(
	inner: &Inner,
	commands: &mut Peekable<UnboundedReceiver<Command>>,
	attempt: &mut u32,
	server_delay_ms: Option<u64>,
) -> bool {
	if !OnlineManager::is_online_untracked() {
		inner.set_state(LiveState::Offline);
		let resumed = wait_until_online_or_probe(inner, commands).await;
		if resumed {
			*attempt = 0;
		}
		return resumed;
	}

	let delay = if let Some(after_ms) = server_delay_ms {
		Duration::from_millis(after_ms.min(BACKOFF_MAX))
	} else {
		let delay_ms = jittered_backoff_ms(*attempt, next_jitter_u64());
		*attempt = attempt.saturating_add(1);
		Duration::from_millis(delay_ms)
	};

	inner.set_state(LiveState::Reconnecting {
		attempt: (*attempt).max(1),
		next_in: delay,
	});

	let sleep = leptoskit_query::try_sleep(delay).fuse();
	futures::pin_mut!(sleep);

	loop {
		let command = commands.next().fuse();
		futures::pin_mut!(command);

		match futures::future::select(sleep.as_mut(), command).await {
			Either::Left((Ok(()), _)) => return true,
			Either::Left((Err(error), _)) => {
				leptoskit_log::warn!("leptoskit_rpc: reconnect paused: {error}");
				inner.set_state(LiveState::Offline);
				let resumed = wait_for_retry_command(commands).await;
				if resumed {
					inner.transport.on_network_change();
				}
				return resumed;
			}
			Either::Right((None, _)) => return false,
			Either::Right((Some(Command::OnlineChanged(false)), _)) => {
				inner.set_state(LiveState::Offline);
				let resumed = wait_until_online_or_probe(inner, commands).await;
				if resumed {
					*attempt = 0;
				}
				return resumed;
			}
			Either::Right((Some(Command::NetworkChanged), _)) => {
				inner.transport.on_network_change();
				*attempt = 0;
				return true;
			}
			Either::Right((
				Some(Command::Reconnect | Command::Probe { .. } | Command::FlushOfflineQueue),
				_,
			)) => {
				*attempt = 0;
				return true;
			}
			Either::Right((
				Some(Command::OnlineChanged(true) | Command::FocusChanged(true)),
				_,
			)) if server_delay_ms.is_none() => {
				inner.transport.on_network_change();
				*attempt = 0;
				return true;
			}
			Either::Right((Some(_), _)) => {}
		}
	}
}

/// Subscriptions and queued calls are retained by `Inner` and sent by the
/// next handshake. Teardown and flow-control messages alone create no work.
async fn wait_for_retry_command(commands: &mut Peekable<UnboundedReceiver<Command>>) -> bool {
	while let Some(command) = commands.next().await {
		if matches!(
			command,
			Command::Subscribe(_)
				| Command::Mutate(_)
				| Command::Act(_)
				| Command::Join(_)
				| Command::Stream(_)
				| Command::Reauthenticate
				| Command::RefreshCredentials { .. }
				| Command::Reconnect
				| Command::Probe { .. }
				| Command::NetworkChanged
				| Command::FlushOfflineQueue
				| Command::OnlineChanged(true)
		) {
			return true;
		}
	}

	false
}

/// Reads as the identity the credentials now hold: a bearer token in an
/// `auth` frame on this connection, or a fresh connection for anything
/// else. A `refreshed` re-authentication re-proves the same identity with a
/// new header, so what is queued keeps going out restamped; any other
/// change of identity drops what another one queued.
async fn read_as_new_identity(
	inner: &Inner,
	connection: &dyn Connection,
	tx_schema_cache: &Mutex<leptoskit_wire::SchemaCache>,
	refreshed: bool,
) -> Reauthenticated {
	if !inner.reauthenticate.swap(false, Ordering::SeqCst) {
		// A reconnect already read as the new identity.
		return Reauthenticated::InPlace;
	}

	inner.auth_pending.fetch_add(1, Ordering::SeqCst);
	inner.forget_results();

	if let Some(token) = token(inner).await {
		if refreshed {
			restamp_calls(inner, current_stamp(inner).as_ref());
			inner.queue_changed(None);
		} else {
			drop_foreign_calls(inner);
		}

		if send(
			inner,
			connection,
			tx_schema_cache,
			&ClientFrame::Auth { token },
		)
		.await
		{
			Reauthenticated::InPlace
		} else {
			Reauthenticated::Closed
		}
	} else {
		inner.forget_results();
		if refreshed {
			restamp_calls(inner, current_stamp(inner).as_ref());
			inner.queue_changed(None);
		} else {
			drop_foreign_calls(inner);
		}
		Reauthenticated::Reconnect
	}
}

/// Authenticates, says hello with what the client already holds, and
/// restores the rest.
///
/// The token goes first, so the queries resume as the identity whose
/// results the client holds. When the sign-in changed while the client was
/// away, nothing resumes: every query takes a fresh first value.
async fn handshake(
	inner: &Inner,
	connection: &dyn Connection,
	tx_schema_cache: &Mutex<leptoskit_wire::SchemaCache>,
) -> bool {
	let epoch = inner.connection.fetch_add(1, Ordering::SeqCst) + 1;
	let changed = inner.reauthenticate.swap(false, Ordering::SeqCst);
	let unfinished = inner.auth_pending.swap(0, Ordering::SeqCst) > 0;

	if changed || unfinished {
		inner.forget_results();
	}

	let mut batch = Vec::new();
	if let Some(token) = token(inner).await {
		inner.auth_pending.fetch_add(1, Ordering::SeqCst);
		batch.push(ClientFrame::Auth { token });
	}

	let queries: Vec<ResumeQuery> = inner
		.subscribers()
		.iter_mut()
		.filter(|(_, subscriber)| subscriber.ready)
		.map(|(&id, subscriber)| {
			subscriber.sent = Some(epoch);
			ResumeQuery {
				id,
				query: subscriber.name.clone(),
				args: subscriber.args.clone(),
			}
		})
		.collect();
	let version = inner.version.load(Ordering::Relaxed);
	let log_epoch = lock(&inner.epoch).clone();
	let resume = if version == 0 && log_epoch.is_none() && queries.is_empty() {
		None
	} else {
		Some(Resume {
			version,
			epoch: log_epoch,
			queries,
		})
	};
	batch.push(ClientFrame::Hello { resume });
	collect_resubscribe(inner, epoch, &mut batch);
	// Whoever the handshake signed in as keeps only what they dispatched.
	drop_foreign_calls(inner);

	let has_actions = !inner.actions().is_empty();
	if has_actions {
		// Flush Auth + Hello + pending subscriptions before marking any
		// at-most-once action as sent on the offline store.
		if !send_frames(inner, connection, tx_schema_cache, &batch).await {
			return false;
		}
		batch.clear();
	}

	collect_resend_calls(inner, &mut batch).await;
	collect_reopen_streams(inner, &mut batch);
	collect_rejoin(inner, &mut batch);

	send_frames(inner, connection, tx_schema_cache, &batch).await
}

/// Converts a sendable command into its wire frame, if still relevant.
async fn command_to_frame(inner: &Inner, command: Command) -> Option<ClientFrame> {
	match command {
		Command::Subscribe(id) => {
			let epoch = inner.connection.load(Ordering::SeqCst);

			match inner.subscribers().get_mut(&id) {
				Some(subscriber) if subscriber.sent != Some(epoch) => {
					subscriber.sent = Some(epoch);
					Some(ClientFrame::Sub {
						id,
						query: subscriber.name.clone(),
						args: subscriber.args.clone(),
					})
				}

				// The handshake already sent it on this connection, or the
				// screen that wanted it is gone.
				_ => None,
			}
		}
		Command::Unsubscribe(id) => Some(ClientFrame::Unsub { id }),

		Command::Mutate(id) => mutation_frame(inner, id),

		Command::Join(key) => inner.channels().get(&key).map(|channel| ClientFrame::Join {
			channel: key,
			name: channel.name.clone(),
			args: channel.args.clone(),
			state: channel.state.clone(),
		}),

		Command::Act(id) => action_frame(inner, id).await,

		Command::Leave(key) => Some(ClientFrame::Leave { channel: key }),
		Command::Signal(key, message) => Some(ClientFrame::Signal {
			channel: key,
			message,
		}),

		Command::Stream(id) => stream_frame(inner, id),

		Command::Credit(id, n) => inner
			.streams()
			.contains_key(&id)
			.then_some(ClientFrame::Credit { stream: id, n }),
		Command::Cancel(id) => Some(ClientFrame::Cancel { stream: id }),
		Command::Reauthenticate
		| Command::RefreshCredentials { .. }
		| Command::Reconnect
		| Command::Probe { .. }
		| Command::NetworkChanged
		| Command::FlushOfflineQueue
		| Command::OnlineChanged(_)
		| Command::FocusChanged(_) => None,
	}
}

/// A mutation's frame, the first time it goes out on this connection.
fn mutation_frame(inner: &Inner, id: u32) -> Option<ClientFrame> {
	let mut mutations = inner.mutations();
	let mutation = mutations.get_mut(&id).filter(|mutation| !mutation.sent)?;
	mutation.sent = true;
	mutation.attempted = true;
	Some(ClientFrame::Mutate {
		request: id,
		name: mutation.name.clone(),
		args: mutation.args.clone(),
		key: mutation.key.clone(),
	})
}

/// An action's frame, the only time it goes out. The device forgets it
/// first, so an app that stops while it is in flight never sends it again.
async fn action_frame(inner: &Inner, id: u32) -> Option<ClientFrame> {
	let frame = {
		let mut actions = inner.actions();
		let action = actions.get_mut(&id).filter(|action| !action.sent)?;
		action.sent = true;
		ClientFrame::Act {
			request: id,
			name: action.name.clone(),
			args: action.args.clone(),
		}
	};

	if inner.offline.is_some() {
		let (done, landed) = oneshot::channel();
		inner.queue_changed(Some(done));
		let _ = landed.await;
	}

	Some(frame)
}

/// A stream's opening frame, the first time it goes out on this
/// connection: from its last cursor when it resumes, with room for what the
/// app isn't holding.
fn stream_frame(inner: &Inner, id: u32) -> Option<ClientFrame> {
	let mut streams = inner.streams();
	let stream = streams.get_mut(&id).filter(|stream| !stream.opened)?;
	stream.opened = true;
	let mut args = stream.args.clone();

	if let (Some(cursor), Value::Object(fields)) = (&stream.cursor, &mut args) {
		fields.insert("cursor".to_owned(), cursor.clone());
	}

	stream.counts.taken.store(0, Ordering::Relaxed);
	let held = stream.counts.buffered.load(Ordering::Relaxed);
	let effective_window = stream
		.counts
		.window
		.load(Ordering::Relaxed)
		.max(stream.window);
	Some(ClientFrame::Stream {
		stream: id,
		name: stream.name.clone(),
		args,
		credits: effective_window.saturating_sub(held).max(1),
	})
}

#[cfg_attr(
	not(test),
	allow(dead_code, reason = "unit tests drive dispatch directly")
)]
fn dispatch(inner: &Inner, text: &str) {
	match dispatch_inner(inner, text) {
		DispatchEvent::Reconnect { .. } => {
			let _ = inner.commands.unbounded_send(Command::Reconnect);
		}
		DispatchEvent::RefreshCredentials { refused } => {
			let _ = inner
				.commands
				.unbounded_send(Command::RefreshCredentials { refused });
		}
		DispatchEvent::Welcome { .. } | DispatchEvent::Other => {}
	}
}

#[cfg_attr(
	not(test),
	allow(dead_code, reason = "unit tests drive dispatch directly")
)]
fn dispatch_inner(inner: &Inner, text: &str) -> DispatchEvent {
	let Ok(frame) = serde_json::from_str::<ServerFrame>(text) else {
		return DispatchEvent::Other;
	};
	dispatch_frame(inner, frame)
}

fn dispatch_frame(inner: &Inner, frame: ServerFrame) -> DispatchEvent {
	match frame {
		ServerFrame::Transition(transition) => apply_transition(inner, transition),
		ServerFrame::Done {
			request,
			ok,
			err,
			version,
		} => finish(inner, request, ok, err, version),
		ServerFrame::AuthStatus { refused, expiring } => {
			if !refused && !expiring {
				let _ =
					inner
						.auth_pending
						.try_update(Ordering::SeqCst, Ordering::SeqCst, |pending| {
							Some(pending.saturating_sub(1))
						});
			}

			if refused || expiring {
				return DispatchEvent::RefreshCredentials { refused };
			}
		}
		ServerFrame::Reconnect { after_ms } => {
			return DispatchEvent::Reconnect { after_ms };
		}
		ServerFrame::Signal {
			channel,
			from,
			message,
		} => {
			send_channel(inner, &channel, ChannelEvent::Signal { from, message });
		}
		ServerFrame::Presence { channel, members } => {
			send_channel(inner, &channel, ChannelEvent::Presence(members));
		}
		ServerFrame::ChannelError { channel, err } => {
			send_channel(inner, &channel, ChannelEvent::Error(err));
		}
		ServerFrame::Item {
			stream,
			value,
			cursor,
		} => {
			let mut streams = inner.streams();

			if let Some(open) = streams.get_mut(&stream) {
				if cursor.is_some() {
					open.cursor = cursor;
				}

				open.counts.buffered.fetch_add(1, Ordering::Relaxed);
				let _ = open.sender.unbounded_send(StreamEvent::Item(value));
			}
		}
		ServerFrame::End {
			stream,
			reason,
			err,
		} => end_stream(inner, stream, EndReason::from_frame(&reason, err)),
		// The welcome's version is the server's, not this client's: its
		// results reach a version only through a transition.
		ServerFrame::Welcome {
			heartbeat_seconds,
			epoch,
			..
		} => {
			*lock(&inner.epoch) = epoch;
			return DispatchEvent::Welcome { heartbeat_seconds };
		}
		ServerFrame::Pong | ServerFrame::Unknown => {}
	}

	DispatchEvent::Other
}

/// A stream ended. One the server interrupted on an open connection, as
/// when it changed who it reads as, opens again if it can resume.
fn end_stream(inner: &Inner, stream: u32, reason: EndReason) {
	let mut streams = inner.streams();

	if reason == EndReason::Interrupted
		&& let Some(open) = streams.get_mut(&stream).filter(|open| open.resumable)
	{
		open.opened = false;
		let _ = inner.commands.unbounded_send(Command::Stream(stream));

		return;
	}

	if let Some(open) = streams.remove(&stream) {
		let _ = open.sender.unbounded_send(StreamEvent::End(reason));
	}
}

/// Hands each changed result to the subscriber watching for it, then
/// resolves the calls whose writes the transition reaches.
fn apply_transition(inner: &Inner, transition: Transition) {
	{
		let mut subscribers = inner.subscribers();

		for update in transition.updates {
			if let Some(subscriber) = subscribers.get_mut(&update.id) {
				if matches!(update.update, Update::Ok(_)) {
					subscriber.ready = true;
				}

				let _ = subscriber.sender.unbounded_send(update.update);
			}
		}
	}

	inner.version.store(transition.to, Ordering::Relaxed);
	inner.update_status(|status| {
		if let LiveState::Live { version } = &mut status.state {
			*version = transition.to;
		}
	});
	let reached: Vec<Waiting> = {
		let mut waiting = inner.waiting();
		let (reached, still): (Vec<Waiting>, Vec<Waiting>) = waiting
			.drain(..)
			.partition(|call| call.version <= transition.to);
		*waiting = still;
		reached
	};

	for call in reached {
		let _ = call.sender.send(Ok(call.answer));
	}
}

/// Answers a finished call once the client holds its writes, or sends a
/// subscription's first value (or initial error).
fn finish(inner: &Inner, request: u32, ok: Option<Value>, err: Option<WireError>, version: u64) {
	let was_call =
		inner.mutations().contains_key(&request) || inner.actions().contains_key(&request);
	inner.dequeue(request);

	let Some(sender) = inner.pending().remove(&request) else {
		if !was_call && let Some(subscriber) = inner.subscribers().get_mut(&request) {
			if let Some(value) = ok {
				// A subscription's first value.
				subscriber.ready = true;
				let _ = subscriber.sender.unbounded_send(Update::Ok(value));
			} else if let Some(error) = err {
				let _ = subscriber.sender.unbounded_send(Update::Err(error));
			}
		}

		return;
	};

	let answer = match err {
		// A failed call wrote nothing.
		Some(error) => Err(error),
		None => Ok(ok.unwrap_or(Value::Null)),
	};

	match answer {
		Ok(answer) if inner.version.load(Ordering::Relaxed) < version => {
			inner.waiting().push(Waiting {
				version,
				sender,
				answer,
			});
		}

		answer => {
			let _ = sender.send(answer);
		}
	}
}

/// Refused credentials make every result an error until the app signs in
/// again.
fn refuse(inner: &Inner, refused: bool) {
	if !refused {
		return;
	}

	inner.forget_results();
	let error = WireError {
		status: 401,
		message: "sign in again to watch this".to_owned(),
		code: None,
		retry_after: None,
	};
	inner.mutations().clear();
	inner.actions().clear();
	inner.queue().clear();
	inner.queue_changed(None);

	for (_, pending) in inner.pending().drain() {
		let _ = pending.send(Err(error.clone()));
	}

	for waiting in inner.waiting().drain(..) {
		let _ = waiting.sender.send(Err(error.clone()));
	}

	let subscribers = inner.subscribers();

	for subscriber in subscribers.values() {
		let _ = subscriber.sender.unbounded_send(Update::Err(WireError {
			status: 401,
			message: "sign in again to watch this".to_owned(),
			code: None,
			retry_after: None,
		}));
	}
}

/// Sends a channel event to the app watching that channel, if any.
fn send_channel(inner: &Inner, channel: &str, event: ChannelEvent) {
	if let Some(joined) = inner.channels().get(channel) {
		let _ = joined.sender.unbounded_send(event);
	}
}

/// Collects subscriptions that haven't had their first value yet: the rest
/// resumed in `hello`. Records which handshake sent each one, so the command
/// that woke the connection doesn't send it again.
fn collect_resubscribe(inner: &Inner, epoch: u64, out: &mut Vec<ClientFrame>) {
	out.extend(
		inner
			.subscribers()
			.iter_mut()
			.filter(|(_, subscriber)| !subscriber.ready)
			.map(|(&id, subscriber)| {
				subscriber.sent = Some(epoch);
				ClientFrame::Sub {
					id,
					query: subscriber.name.clone(),
					args: subscriber.args.clone(),
				}
			}),
	);
}

/// Collects every waiting mutation, and every action not yet sent, in the
/// order they were dispatched, dropping any call whose [`OfflinePrecondition`]
/// returns `false`.
async fn collect_resend_calls(inner: &Inner, out: &mut Vec<ClientFrame>) {
	let queue: Vec<u32> = inner.queue().iter().copied().collect();

	for id in queue {
		if !inner.check_precondition(id) {
			continue;
		}

		let frame = match mutation_frame(inner, id) {
			Some(frame) => Some(frame),
			None => action_frame(inner, id).await,
		};

		if let Some(frame) = frame {
			out.push(frame);
		}
	}
}

/// Collects reopen frames for resumable streams, each from its last cursor.
fn collect_reopen_streams(inner: &Inner, out: &mut Vec<ClientFrame>) {
	let ids: Vec<u32> = inner.streams().keys().copied().collect();

	for id in ids {
		if let Some(frame) = stream_frame(inner, id) {
			out.push(frame);
		}
	}
}

fn collect_rejoin(inner: &Inner, out: &mut Vec<ClientFrame>) {
	out.extend(
		inner
			.channels()
			.iter()
			.map(|(key, channel)| ClientFrame::Join {
				channel: key.clone(),
				name: channel.name.clone(),
				args: channel.args.clone(),
				state: channel.state.clone(),
			}),
	);
}

/// Stamps an authorization header using deterministic 64-bit FNV-1a so
/// persisted offline queues keep matching the same identity across process
/// restarts, targets, and toolchain upgrades without storing the credential.
fn header_stamp(header: &str) -> String {
	const FNV_OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
	const FNV_PRIME: u64 = 0x0100_0000_01b3;

	let mut hash = FNV_OFFSET_BASIS;
	for byte in header.as_bytes() {
		hash ^= u64::from(*byte);
		hash = hash.wrapping_mul(FNV_PRIME);
	}
	format!("{hash:016x}")
}

/// Stamps whoever the credentials hold now, and leaves the header where the
/// dispatch path reads it: the stamp the next handshake would send. `None`
/// when the identity is a cookie's, or nobody's.
async fn stamp_identity(inner: &Inner) -> Option<String> {
	let header = match inner.credentials.as_ref() {
		Some(credentials) => credentials.authorization().await.ok().flatten(),
		None => None,
	};

	lock(&inner.authorization).clone_from(&header);
	header.as_deref().map(header_stamp)
}

/// The stamp of the header the last handshake or refresh sent: whoever the
/// connection is signed in as, as the dispatch path saw it.
fn current_stamp(inner: &Inner) -> Option<String> {
	lock(&inner.authorization).as_deref().map(header_stamp)
}

/// Stamps every queued call as whoever the credentials hold now: a refresh
/// re-proves the same identity with a new header, and a call dispatched
/// before the client first read the credentials was always theirs.
fn restamp_calls(inner: &Inner, stamp: Option<&String>) {
	let queue: Vec<u32> = inner.queue().iter().copied().collect();
	let mut mutations = inner.mutations();
	let mut actions = inner.actions();

	for id in queue {
		if let Some(mutation) = mutations.get_mut(&id) {
			mutation.as_identity = stamp.cloned();
			mutation.estimated_bytes = mutation_bytes(mutation);
		} else if let Some(action) = actions.get_mut(&id) {
			action.as_identity = stamp.cloned();
			action.estimated_bytes = action_bytes(action);
		}
	}
}

/// Takes every queued call stamped for another identity off the queue, and
/// fails the calls waiting on it: a queued call goes out only as whoever
/// dispatched it. The device's copy is rewritten to what is left; restored
/// calls wait on nobody, the run that dispatched them being gone.
fn drop_foreign_calls(inner: &Inner) {
	let stamp = current_stamp(inner);
	let queued: Vec<u32> = inner.queue().iter().copied().collect();
	let mut dropped = Vec::new();

	for id in queued {
		let as_identity = if let Some(mutation) = inner.mutations().get(&id) {
			mutation.as_identity.clone()
		} else {
			match inner.actions().get(&id) {
				Some(action) => action.as_identity.clone(),
				None => continue,
			}
		};

		if as_identity.as_deref() != stamp.as_deref() {
			inner.dequeue(id);
			dropped.push(id);
		}
	}

	if dropped.is_empty() {
		return;
	}

	let error = WireError {
		status: 401,
		message: "queued as another sign-in; it was not sent".to_owned(),
		code: None,
		retry_after: None,
	};

	for id in dropped {
		if let Some(pending) = inner.pending().remove(&id) {
			let _ = pending.send(Err(error.clone()));
		}
	}
}

async fn token(inner: &Inner) -> Option<String> {
	let credentials = inner.credentials.as_ref()?;
	let header = credentials.authorization().await.ok().flatten();
	lock(&inner.authorization).clone_from(&header);
	header
		.as_deref()
		.and_then(|header| header.strip_prefix("Bearer ").map(str::to_owned))
}

static CLIENT: OnceLock<LiveClient> = OnceLock::new();

/// Initializes the browser `wasm-bindgen` executor if no local executor is
/// installed yet so `configure` can run before `hydrate_body` / `hydrate_lazy`.
#[cfg(all(feature = "web", not(feature = "guest"), target_arch = "wasm32"))]
fn ensure_browser_executor() {
	let _ = Executor::try_init_wasm_bindgen();
}

#[cfg(not(all(feature = "web", not(feature = "guest"), target_arch = "wasm32")))]
fn ensure_browser_executor() {}

/// Bridges the native host's `network` plugin into `OnlineManager` (online
/// hint and metered flag) and triggers [`notify_network_change`] whenever the
/// active transport, connection type, or metered flag changes while remaining
/// online (such as Wi-Fi <-> Cellular roaming where `set_online(true)` would
/// otherwise be a no-op).
#[cfg(all(feature = "guest", target_arch = "wasm32"))]
fn install_native_network_listener() {
	static INSTALLED: AtomicBool = AtomicBool::new(false);
	if INSTALLED.swap(true, Ordering::SeqCst) {
		return;
	}

	Executor::spawn_local(async {
		let mut previous: Option<(
			bool,
			bool,
			leptoskit_plugin_network::Connection,
			leptoskit_plugin_network::Transports,
		)> = None;
		let _ = leptoskit_plugin_network::guest::subscribe_default(move |snapshot| {
			let online = snapshot.is_online_hint();
			let metered = snapshot.is_metered();
			let current = (online, metered, snapshot.connection, snapshot.transports);
			OnlineManager::set_online(online);
			OnlineManager::set_metered(metered);
			if let Some((was_online, was_metered, was_connection, was_transports)) = previous
				&& was_online
				&& online && (was_metered != metered
				|| was_connection != snapshot.connection
				|| was_transports != snapshot.transports)
			{
				notify_network_change();
			}
			previous = Some(current);
			true
		})
		.await;
	});
}

#[cfg(not(all(feature = "guest", target_arch = "wasm32")))]
fn install_native_network_listener() {}

/// Starts the app's live client from the configuration
/// [`configure`](super::configure) was given. Does nothing when it is
/// already running, or when this platform has no socket.
pub(crate) fn install(config: &ClientConfig) {
	ensure_browser_executor();

	if CLIENT.get().is_some() {
		return;
	}

	if let Some(transport) = transport(config, None) {
		let _ = CLIENT.set(LiveClient::new(config, transport));
	}
}

/// Starts the app's live client over ranked multi-route failover endpoints.
/// Does nothing when a live client is already running or on non-socket targets.
pub(crate) fn install_routes(
	config: &ClientConfig,
	routes: Vec<super::routes::RouteEndpoint>,
	policy: super::routes::RoutePolicy,
	preflight: Arc<dyn super::routes::RoutePreflight>,
	active_origin: Arc<RwLock<Option<String>>>,
) {
	ensure_browser_executor();

	if CLIENT.get().is_some() {
		return;
	}

	if let Some(transport) = multi_route_transport(config, routes, policy, preflight, active_origin)
	{
		let _ = CLIENT.set(LiveClient::new(config, transport));
	}
}

/// Each service's live client, made the first time a screen watches one of
/// its queries. They live as long as the app, as the app's own does.
static SERVICE_CLIENTS: Mutex<Option<HashMap<&'static str, &'static LiveClient>>> =
	Mutex::new(None);

/// The live client for operations `service` runs, or the app's own for
/// `None`. A service's client connects to
/// `{origin}/_leptoskit/services/<service>/live`, once
/// [`configure`](super::configure) has been called, with only the
/// credentials [`ClientConfig::service_credentials`] names for it, and no
/// offline queue: its mutations go over HTTP while its socket is down.
pub(crate) fn client_for(service: Option<&'static str>) -> Option<&'static LiveClient> {
	let Some(service) = service else {
		return CLIENT.get();
	};
	// Only an app that configured its client holds live connections.
	CLIENT.get()?;
	let mut clients = lock(&SERVICE_CLIENTS);
	let clients = clients.get_or_insert_with(HashMap::new);

	if let Some(client) = clients.get(service) {
		return Some(client);
	}

	let config = super::services::for_service(&super::services::config(), service);
	let transport = transport(&config, Some(service))?;
	let client: &'static LiveClient = Box::leak(Box::new(LiveClient::new(&config, transport)));
	clients.insert(service, client);
	Some(client)
}

/// The app's live client.
///
/// # Panics
///
/// If the client was never configured, or this platform has no socket.
#[must_use]
pub fn client() -> &'static LiveClient {
	CLIENT
		.get()
		.expect("call rpc::client::configure before using a live query")
}

/// Whether this build can hold a live connection.
#[must_use]
pub fn available() -> bool {
	CLIENT.get().is_some()
}

/// Makes `client` the app's live client, as [`configure`](super::configure)
/// does on a platform with a socket: how a native test drives the hooks
/// against a real server. Returns `false` when one is already installed.
#[cfg(feature = "live")]
pub(crate) fn install_client(client: LiveClient) -> bool {
	CLIENT.set(client).is_ok()
}

/// Has the app's live connection read as whoever its credentials now say:
/// call it after signing in, signing out, or renewing a token.
/// `leptoskit_auth`'s client calls it itself, with its `rpc` feature on.
/// It also forgets the tokens that told services who was signed in, so
/// their next calls and connections ask the app for the new person's, or
/// go anonymously after a sign-out.
pub fn reauthenticate() {
	// A service's token names whoever was signed in: ask for a new one, and
	// drop cached conditional-GET responses from the previous identity.
	super::services::forget_identities();
	super::protocol::invalidate_http_cache();

	if let Some(live) = CLIENT.get() {
		live.reauthenticate();
	}

	if let Some(clients) = lock(&SERVICE_CLIENTS).as_ref() {
		for live in clients.values() {
			live.reauthenticate();
		}
	}
}

/// Wakes reconnection (when backing off or offline) or immediately drains any
/// unsent queued calls on the app's live client.
pub fn flush_offline_queue() {
	if let Some(live) = CLIENT.get() {
		live.flush_offline_queue();
	}
}

/// Notifies the app's live client (and any active service clients) that the
/// host's network path changed — for example when [`super::EgressIpTracker`]
/// detects a local egress IP switch.
pub fn notify_network_change() {
	if let Some(live) = CLIENT.get() {
		live.notify_network_change();
	}

	if let Some(clients) = lock(&SERVICE_CLIENTS).as_ref() {
		for live in clients.values() {
			live.notify_network_change();
		}
	}
}

/// Where the live connection is, and how many calls wait for it, as a
/// signal: for a banner that says "Reconnecting…" or "3 changes waiting".
///
/// ```ignore
/// let status = rpc::use_live_status();
/// let banner = move || match status.get().state {
/// 	LiveState::Reconnecting { .. } => Some("Reconnecting…"),
/// 	_ => None,
/// };
/// ```
///
/// Without a live connection, as while the server renders, it stays
/// [`LiveStatus::OFFLINE`].
#[track_caller]
pub fn use_live_status() -> ReadSignal<LiveStatus> {
	let Some(live) = CLIENT.get() else {
		return RwSignal::new(LiveStatus::OFFLINE).read_only();
	};
	let status = RwSignal::new(live.status());
	let mut changes = live.watch_status();
	// It may have changed between reading it and watching it.
	status.set(live.status());
	Executor::spawn_local(async move {
		while let Some(next) = changes.next().await {
			if status.try_set(next).is_some() {
				// The signal was disposed with its component.
				break;
			}
		}
	});
	status.read_only()
}

#[cfg(any(
	all(
		feature = "web",
		not(feature = "guest"),
		target_arch = "wasm32",
		target_os = "unknown"
	),
	all(feature = "guest", target_arch = "wasm32", target_os = "unknown"),
))]
fn transport(config: &ClientConfig, service: Option<&str>) -> Option<Arc<dyn Transport>> {
	let origin = config.origin.clone().or_else(page_origin)?;
	// A service's routes live under its prefix on the same origin.
	let origin = match service {
		Some(service) => super::services::service_origin(Some(&origin), service),
		None => origin,
	};

	let socket = Arc::new(Socket {
		url: socket_url(&origin, &config.live_path),
	});

	// The browser falls back to server-sent events; a native guest's HTTP
	// plugin can't stream, so it keeps the socket.
	#[cfg(all(
		feature = "web",
		not(feature = "guest"),
		target_arch = "wasm32",
		target_os = "unknown"
	))]
	return Some(Arc::new(Fallback::new(
		socket,
		Arc::new(events::EventStream::new(&format!(
			"{origin}{}",
			live_mount(&config.live_path)
		))),
	)));

	#[cfg(not(all(
		feature = "web",
		not(feature = "guest"),
		target_arch = "wasm32",
		target_os = "unknown"
	)))]
	Some(socket)
}

#[cfg(not(any(
	all(
		feature = "web",
		not(feature = "guest"),
		target_arch = "wasm32",
		target_os = "unknown"
	),
	all(feature = "guest", target_arch = "wasm32", target_os = "unknown"),
)))]
fn transport(_config: &ClientConfig, _service: Option<&str>) -> Option<Arc<dyn Transport>> {
	None
}

#[cfg(any(
	all(
		feature = "web",
		not(feature = "guest"),
		target_arch = "wasm32",
		target_os = "unknown"
	),
	all(feature = "guest", target_arch = "wasm32", target_os = "unknown"),
))]
fn multi_route_transport(
	config: &ClientConfig,
	routes: Vec<super::routes::RouteEndpoint>,
	policy: super::routes::RoutePolicy,
	preflight: Arc<dyn super::routes::RoutePreflight>,
	active_origin: Arc<RwLock<Option<String>>>,
) -> Option<Arc<dyn Transport>> {
	if routes.is_empty() {
		return transport(config, None);
	}
	let live_path = config.live_path.clone();
	let dialer: super::routes::RouteDialFn = Arc::new(move |endpoint| {
		let socket = Socket {
			url: socket_url(&endpoint.origin, &live_path),
		};
		socket.connect()
	});
	Some(Arc::new(
		super::routes::MultiRouteTransport::new(routes, policy, preflight, dialer)
			.with_active_origin(active_origin),
	))
}

#[cfg(not(any(
	all(
		feature = "web",
		not(feature = "guest"),
		target_arch = "wasm32",
		target_os = "unknown"
	),
	all(feature = "guest", target_arch = "wasm32", target_os = "unknown"),
)))]
fn multi_route_transport(
	_config: &ClientConfig,
	_routes: Vec<super::routes::RouteEndpoint>,
	_policy: super::routes::RoutePolicy,
	_preflight: Arc<dyn super::routes::RoutePreflight>,
	_active_origin: Arc<RwLock<Option<String>>>,
) -> Option<Arc<dyn Transport>> {
	None
}

#[cfg_attr(
	not(any(
		all(
			feature = "web",
			not(feature = "guest"),
			target_arch = "wasm32",
			target_os = "unknown"
		),
		all(feature = "guest", target_arch = "wasm32", target_os = "unknown"),
	)),
	allow(dead_code, reason = "only the browser and native apps open sockets")
)]
fn socket_url(origin: &str, live_path: &str) -> String {
	let origin = origin.trim_end_matches('/');
	let base = format!("{origin}{}", live_mount(live_path));

	if let Some(rest) = base.strip_prefix("https://") {
		format!("wss://{rest}")
	} else if let Some(rest) = base.strip_prefix("http://") {
		format!("ws://{rest}")
	} else {
		base
	}
}

/// The live mount `path` names: trimmed, and beginning with a slash, the
/// same shape the server's live router serves.
fn live_mount(path: &str) -> String {
	let trimmed = path.trim_matches('/');

	if trimmed.is_empty() {
		crate::live::LIVE_PATH.to_owned()
	} else {
		format!("/{trimmed}")
	}
}

/// The server-sent events stream of the live mount `base`, which is the
/// origin and the live mount, such as `https://app.example/live`.
#[cfg_attr(
	not(all(
		feature = "web",
		not(feature = "guest"),
		target_arch = "wasm32",
		target_os = "unknown"
	)),
	allow(dead_code, reason = "only the browser opens event streams")
)]
fn events_url(base: &str) -> String {
	format!("{}/events", base.trim_end_matches('/'))
}

/// The frames post of the live mount `base`, for `connection`'s client
/// frames.
#[cfg_attr(
	not(all(
		feature = "web",
		not(feature = "guest"),
		target_arch = "wasm32",
		target_os = "unknown"
	)),
	allow(dead_code, reason = "only the browser posts frames")
)]
fn frames_url(base: &str, connection: &str) -> String {
	format!(
		"{}/frames?connection={}",
		base.trim_end_matches('/'),
		connection
	)
}

/// The scheme and authority of `url`, without its path:
/// `wss://example.com` for `wss://example.com/_leptoskit/services/a/live`.
#[cfg_attr(
	not(all(
		feature = "web",
		not(feature = "guest"),
		target_arch = "wasm32",
		target_os = "unknown"
	)),
	allow(dead_code, reason = "only the browser's socket plugin allows origins")
)]
fn url_origin(url: &str) -> Option<&str> {
	let start = url.find("://")? + 3;
	let end = url[start..]
		.find('/')
		.map_or(url.len(), |path| start + path);
	(end > start).then(|| &url[..end])
}

#[cfg(all(
	feature = "web",
	not(feature = "guest"),
	target_arch = "wasm32",
	target_os = "unknown"
))]
fn page_origin() -> Option<String> {
	let window = web_sys::window()?;
	let location = window.location();
	let scheme = location.protocol().ok()?;
	let host = location.host().ok()?;
	Some(format!("{scheme}//{host}"))
}

#[cfg(not(all(
	feature = "web",
	not(feature = "guest"),
	target_arch = "wasm32",
	target_os = "unknown"
)))]
#[allow(dead_code, reason = "the stub keeps the call sites simple")]
fn page_origin() -> Option<String> {
	None
}

/// The WebSocket transport of the platform this build targets.
#[cfg(any(
	all(
		feature = "web",
		not(feature = "guest"),
		target_arch = "wasm32",
		target_os = "unknown"
	),
	all(feature = "guest", target_arch = "wasm32", target_os = "unknown"),
))]
struct Socket {
	url: String,
}

#[cfg(any(
	all(
		feature = "web",
		not(feature = "guest"),
		target_arch = "wasm32",
		target_os = "unknown"
	),
	all(feature = "guest", target_arch = "wasm32", target_os = "unknown"),
))]
impl Transport for Socket {
	fn connect(&self) -> BoxFuture<'static, Result<Box<dyn Connection>, String>> {
		let url = self.url.clone();
		Box::pin(async move { connect(&url).await })
	}
}

#[cfg(all(
	feature = "web",
	not(feature = "guest"),
	target_arch = "wasm32",
	target_os = "unknown"
))]
async fn connect(url: &str) -> Result<Box<dyn Connection>, String> {
	// The socket may live under a service's prefix; the plugin allows
	// whole origins.
	let origin = url_origin(url).ok_or_else(|| "the live URL has no origin".to_owned())?;
	let config =
		leptoskit_plugin_websocket::Config::new([origin]).map_err(|error| error.to_string())?;
	let client =
		leptoskit_plugin_websocket::Client::new(config).map_err(|error| error.to_string())?;
	let (connection, wire) = send_wrapper::SendWrapper::new(async move {
		let connection = client
			.connect(url, &[WIRE_SUBPROTOCOL.to_owned(), SUBPROTOCOL.to_owned()])
			.await
			.map_err(|error| error.to_string())?;
		let wire = connection.protocol() == Some(WIRE_SUBPROTOCOL);
		Ok::<_, String>((connection, wire))
	})
	.await?;
	Ok(Box::new(BrowserConnection {
		connection: Arc::new(send_wrapper::SendWrapper::new(connection)),
		wire,
	}))
}

#[cfg(all(feature = "guest", target_arch = "wasm32", target_os = "unknown"))]
async fn connect(url: &str) -> Result<Box<dyn Connection>, String> {
	let client = leptoskit_plugin_websocket::guest::WebSocketClient::connect()
		.map_err(|error| error.to_string())?;
	let (connection, wire) = send_wrapper::SendWrapper::new(async move {
		let connection = client
			.open(url, &[WIRE_SUBPROTOCOL.to_owned(), SUBPROTOCOL.to_owned()])
			.await
			.map_err(|error| error.to_string())?;
		let wire = connection.protocol().await.ok().flatten().as_deref() == Some(WIRE_SUBPROTOCOL);
		Ok::<_, String>((connection, wire))
	})
	.await?;
	Ok(Box::new(GuestConnection {
		connection: Arc::new(send_wrapper::SendWrapper::new(connection)),
		wire,
	}))
}

#[cfg(all(
	feature = "web",
	not(feature = "guest"),
	target_arch = "wasm32",
	target_os = "unknown"
))]
struct BrowserConnection {
	connection: Arc<send_wrapper::SendWrapper<leptoskit_plugin_websocket::Connection>>,
	wire: bool,
}

#[cfg(all(
	feature = "web",
	not(feature = "guest"),
	target_arch = "wasm32",
	target_os = "unknown"
))]
impl Connection for BrowserConnection {
	fn is_wire(&self) -> bool {
		self.wire
	}

	fn send(&self, text: String) -> BoxFuture<'static, Result<(), String>> {
		let connection = Arc::clone(&self.connection);
		Box::pin(send_wrapper::SendWrapper::new(async move {
			connection
				.send(leptoskit_plugin_websocket::Message::Text(text))
				.await
				.map_err(|error| error.to_string())
		}))
	}

	fn send_binary(&self, bytes: Vec<u8>) -> BoxFuture<'static, Result<(), String>> {
		let connection = Arc::clone(&self.connection);
		Box::pin(send_wrapper::SendWrapper::new(async move {
			connection
				.send(leptoskit_plugin_websocket::Message::Binary(bytes))
				.await
				.map_err(|error| error.to_string())
		}))
	}

	fn next(&self) -> BoxFuture<'static, Result<Option<String>, String>> {
		let connection = Arc::clone(&self.connection);
		Box::pin(send_wrapper::SendWrapper::new(async move {
			loop {
				let message = connection
					.receive()
					.await
					.map_err(|error| error.to_string())?;
				match message {
					Some(leptoskit_plugin_websocket::Message::Text(text)) => return Ok(Some(text)),
					Some(leptoskit_plugin_websocket::Message::Binary(_)) => {}
					None => return Ok(None),
				}
			}
		}))
	}

	fn next_message(&self) -> BoxFuture<'static, Result<Option<WireMessage>, String>> {
		let connection = Arc::clone(&self.connection);
		Box::pin(send_wrapper::SendWrapper::new(async move {
			let message = connection
				.receive()
				.await
				.map_err(|error| error.to_string())?;
			Ok(match message {
				Some(leptoskit_plugin_websocket::Message::Text(text)) => {
					Some(WireMessage::Text(text))
				}
				Some(leptoskit_plugin_websocket::Message::Binary(bytes)) => {
					Some(WireMessage::Binary(bytes))
				}
				None => None,
			})
		}))
	}
}

#[cfg(all(feature = "guest", target_arch = "wasm32", target_os = "unknown"))]
struct GuestConnection {
	connection: Arc<send_wrapper::SendWrapper<leptoskit_plugin_websocket::guest::GuestConnection>>,
	wire: bool,
}

#[cfg(all(feature = "guest", target_arch = "wasm32", target_os = "unknown"))]
impl Connection for GuestConnection {
	fn is_wire(&self) -> bool {
		self.wire
	}

	fn send(&self, text: String) -> BoxFuture<'static, Result<(), String>> {
		let connection = Arc::clone(&self.connection);
		Box::pin(send_wrapper::SendWrapper::new(async move {
			connection
				.send(leptoskit_plugin_websocket::Message::Text(text))
				.await
				.map_err(|error| error.to_string())
		}))
	}

	fn send_binary(&self, bytes: Vec<u8>) -> BoxFuture<'static, Result<(), String>> {
		let connection = Arc::clone(&self.connection);
		Box::pin(send_wrapper::SendWrapper::new(async move {
			connection
				.send(leptoskit_plugin_websocket::Message::Binary(bytes))
				.await
				.map_err(|error| error.to_string())
		}))
	}

	fn next(&self) -> BoxFuture<'static, Result<Option<String>, String>> {
		let connection = Arc::clone(&self.connection);
		Box::pin(send_wrapper::SendWrapper::new(async move {
			loop {
				match connection
					.receive()
					.await
					.map_err(|error| error.to_string())?
				{
					Some(leptoskit_plugin_websocket::Message::Text(text)) => return Ok(Some(text)),
					Some(leptoskit_plugin_websocket::Message::Binary(_)) => {}
					None => return Ok(None),
				}
			}
		}))
	}

	fn next_message(&self) -> BoxFuture<'static, Result<Option<WireMessage>, String>> {
		let connection = Arc::clone(&self.connection);
		Box::pin(send_wrapper::SendWrapper::new(async move {
			let message = connection
				.receive()
				.await
				.map_err(|error| error.to_string())?;
			Ok(match message {
				Some(leptoskit_plugin_websocket::Message::Text(text)) => {
					Some(WireMessage::Text(text))
				}
				Some(leptoskit_plugin_websocket::Message::Binary(bytes)) => {
					Some(WireMessage::Binary(bytes))
				}
				None => None,
			})
		}))
	}
}

/// How many WebSocket connections in a row may fail before the browser
/// client switches to server-sent events.
#[cfg(any(
	test,
	all(
		feature = "web",
		not(feature = "guest"),
		target_arch = "wasm32",
		target_os = "unknown"
	)
))]
const UPGRADES_BEFORE_FALLBACK: u32 = 2;

/// A transport that tries `primary`, and after
/// [`UPGRADES_BEFORE_FALLBACK`] failed connections in a row uses
/// `secondary` from then on: the browser's WebSocket, then server-sent
/// events.
#[cfg(any(
	test,
	all(
		feature = "web",
		not(feature = "guest"),
		target_arch = "wasm32",
		target_os = "unknown"
	)
))]
pub(crate) struct Fallback {
	primary: Arc<dyn Transport>,
	secondary: Arc<dyn Transport>,
	state: Arc<FallbackState>,
}

#[cfg(any(
	test,
	all(
		feature = "web",
		not(feature = "guest"),
		target_arch = "wasm32",
		target_os = "unknown"
	)
))]
#[derive(Default)]
struct FallbackState {
	failures: AtomicU32,
	fallen_back: AtomicBool,
}

#[cfg(any(
	test,
	all(
		feature = "web",
		not(feature = "guest"),
		target_arch = "wasm32",
		target_os = "unknown"
	)
))]
impl Fallback {
	pub(crate) fn new(primary: Arc<dyn Transport>, secondary: Arc<dyn Transport>) -> Self {
		Self {
			primary,
			secondary,
			state: Arc::new(FallbackState::default()),
		}
	}
}

#[cfg(any(
	test,
	all(
		feature = "web",
		not(feature = "guest"),
		target_arch = "wasm32",
		target_os = "unknown"
	)
))]
impl Transport for Fallback {
	fn connect(&self) -> BoxFuture<'static, Result<Box<dyn Connection>, String>> {
		let primary = Arc::clone(&self.primary);
		let secondary = Arc::clone(&self.secondary);
		let state = Arc::clone(&self.state);
		Box::pin(async move {
			if state.fallen_back.load(Ordering::Relaxed) {
				return secondary.connect().await;
			}

			match primary.connect().await {
				Ok(connection) => {
					state.failures.store(0, Ordering::Relaxed);
					Ok(connection)
				}
				Err(error) => {
					let failures = state.failures.fetch_add(1, Ordering::Relaxed) + 1;

					if failures < UPGRADES_BEFORE_FALLBACK {
						return Err(error);
					}

					state.fallen_back.store(true, Ordering::Relaxed);
					secondary.connect().await
				}
			}
		})
	}
}

/// Server-sent events in the browser: an `EventSource` on the live mount's
/// `/events` for the server's frames, and a same-origin `POST` to its
/// `/frames` for each of the client's.
#[cfg(all(
	feature = "web",
	not(feature = "guest"),
	target_arch = "wasm32",
	target_os = "unknown"
))]
mod events {
	use std::sync::Arc;
	use std::sync::Mutex;
	use std::sync::PoisonError;

	use futures::StreamExt;
	use futures::channel::mpsc;
	use leptoskit_query::BoxFuture;
	use send_wrapper::SendWrapper;
	use wasm_bindgen::JsCast;
	use wasm_bindgen::JsValue;
	use wasm_bindgen::closure::Closure;
	use wasm_bindgen_futures::JsFuture;

	use super::Connection;
	use super::Transport;
	use super::events_url;
	use super::frames_url;
	use crate::live::ServerFrame;

	pub(super) struct EventStream {
		/// The origin and the live mount, such as `https://app.example/live`.
		base: String,
	}

	impl EventStream {
		pub(super) fn new(base: &str) -> Self {
			Self {
				base: base.trim_end_matches('/').to_owned(),
			}
		}
	}

	impl Transport for EventStream {
		fn connect(&self) -> BoxFuture<'static, Result<Box<dyn Connection>, String>> {
			let base = self.base.clone();
			Box::pin(SendWrapper::new(async move { open(&base).await }))
		}
	}

	/// The browser objects behind one stream, kept together on its thread.
	struct Source {
		events: web_sys::EventSource,
		_message: Closure<dyn FnMut(web_sys::MessageEvent)>,
		_error: Closure<dyn FnMut(web_sys::Event)>,
	}

	impl Drop for Source {
		fn drop(&mut self) {
			self.events.close();
		}
	}

	struct EventConnection {
		_source: Arc<SendWrapper<Source>>,
		frames: Arc<Mutex<mpsc::UnboundedReceiver<Result<String, String>>>>,
		welcome: Arc<Mutex<Option<String>>>,
		post: String,
	}

	async fn open(base: &str) -> Result<Box<dyn Connection>, String> {
		let source = web_sys::EventSource::new(&events_url(base))
			.map_err(|_| "the event stream wouldn't open".to_owned())?;
		let (sender, mut frames) = mpsc::unbounded::<Result<String, String>>();
		let on_message = sender.clone();
		let message = Closure::<dyn FnMut(web_sys::MessageEvent)>::new(
			move |event: web_sys::MessageEvent| {
				if let Some(text) = event.data().as_string() {
					let _ = on_message.unbounded_send(Ok(text));
				}
			},
		);
		let closing = source.clone();
		let error = Closure::<dyn FnMut(web_sys::Event)>::new(move |_: web_sys::Event| {
			// The client reconnects and resumes itself, rather than letting
			// the event source retry from its last event alone.
			closing.close();
			let _ = sender.unbounded_send(Err("the event stream closed".to_owned()));
		});
		source.set_onmessage(Some(message.as_ref().unchecked_ref()));
		source.set_onerror(Some(error.as_ref().unchecked_ref()));

		let source = Source {
			events: source,
			_message: message,
			_error: error,
		};

		// The welcome names the connection that posts go to.
		let welcome = match frames.next().await {
			Some(Ok(text)) => text,
			Some(Err(error)) => return Err(error),
			None => return Err("the event stream closed".to_owned()),
		};

		let Ok(ServerFrame::Welcome { connection, .. }) = serde_json::from_str(&welcome) else {
			return Err("the event stream didn't start with a welcome".to_owned());
		};

		Ok(Box::new(EventConnection {
			_source: Arc::new(SendWrapper::new(source)),
			frames: Arc::new(Mutex::new(frames)),
			welcome: Arc::new(Mutex::new(Some(welcome))),
			post: frames_url(base, &connection),
		}))
	}

	impl Connection for EventConnection {
		fn send(&self, text: String) -> BoxFuture<'static, Result<(), String>> {
			let url = self.post.clone();
			Box::pin(SendWrapper::new(async move {
				post(&url, &format!("[{text}]")).await
			}))
		}

		fn send_batch(
			&self,
			frames: Vec<String>,
		) -> Result<BoxFuture<'static, Result<(), String>>, Vec<String>> {
			let url = self.post.clone();
			let batches = super::encode_frame_batches(
				&frames,
				super::SSE_BATCH_MAX_FRAMES,
				super::SSE_BATCH_MAX_BYTES,
			);
			Ok(Box::pin(SendWrapper::new(async move {
				for body in batches {
					post(&url, &body).await?;
				}

				Ok(())
			})))
		}

		fn next(&self) -> BoxFuture<'static, Result<Option<String>, String>> {
			let welcome = self
				.welcome
				.lock()
				.unwrap_or_else(PoisonError::into_inner)
				.take();
			let frames = Arc::clone(&self.frames);
			Box::pin(SendWrapper::new(async move {
				if let Some(welcome) = welcome {
					return Ok(Some(welcome));
				}

				let next = futures::future::poll_fn(|cx| {
					frames
						.lock()
						.unwrap_or_else(PoisonError::into_inner)
						.poll_next_unpin(cx)
				})
				.await;

				match next {
					Some(Ok(text)) => Ok(Some(text)),
					Some(Err(error)) => Err(error),
					None => Ok(None),
				}
			}))
		}
	}

	/// Posts a JSON array body of one or more client frames with the session cookie.
	async fn post(url: &str, body: &str) -> Result<(), String> {
		let failed = |_: JsValue| "couldn't post the frame".to_owned();
		let init = web_sys::RequestInit::new();
		init.set_method("POST");
		init.set_credentials(web_sys::RequestCredentials::SameOrigin);
		let headers = web_sys::Headers::new().map_err(failed)?;
		headers
			.set("content-type", "application/json")
			.map_err(failed)?;
		init.set_headers(&headers);
		init.set_body(&JsValue::from_str(body));
		let window = web_sys::window().ok_or_else(|| "no window to post from".to_owned())?;

		let response: web_sys::Response =
			JsFuture::from(window.fetch_with_str_and_init(url, &init))
				.await
				.map_err(failed)?
				.dyn_into()
				.map_err(failed)?;

		if response.ok() {
			Ok(())
		} else {
			Err(format!(
				"the server refused the frame: {}",
				response.status()
			))
		}
	}
}

fn live_here() -> bool {
	CLIENT.get().is_some()
		|| cfg!(any(
			all(
				feature = "web",
				not(feature = "guest"),
				target_arch = "wasm32",
				target_os = "unknown"
			),
			all(
				feature = "guest",
				target_arch = "wasm32",
				target_os = "unknown"
			),
		))
}

/// What a channel's screen sees: who is in it, what they sent, and a way
/// to send.
pub struct ChannelHandle<C: Channel> {
	key: StoredValue<Option<String>>,
	members: RwSignal<Vec<PresenceMember>>,
	signals: RwSignal<Vec<C::Message>>,
}

impl<C: Channel> ChannelHandle<C> {
	/// Who is in the channel now, newest presence first.
	pub fn members(&self) -> ReadSignal<Vec<PresenceMember>> {
		self.members.read_only()
	}

	/// The last 100 messages the others sent, oldest first.
	pub fn signals(&self) -> ReadSignal<Vec<C::Message>> {
		self.signals.read_only()
	}

	/// Sends a message to everyone else in the channel.
	#[expect(
		clippy::needless_pass_by_value,
		reason = "a signal reads `chat.signal(Typing { … })`: the message is built for it"
	)]
	pub fn signal(&self, message: C::Message) {
		let Some(key) = self.key.get_value() else {
			return;
		};

		if let Some(live) = client_for(C::SERVICE) {
			live.signal::<C>(&key, &message);
		}
	}

	/// Forgets the messages received so far.
	pub fn clear_signals(&self) {
		self.signals.set(Vec::new());
	}
}

/// Joins a channel while the component is mounted, and leaves when the
/// join arguments change or it unmounts.
///
/// ```ignore
/// let chat = rpc::use_channel::<Chat>(move || Chat { channel });
/// let typing = move || chat.signals().get();
/// chat.signal(Typing { who: me, at: now() });
/// ```
///
/// The `authorize` function runs as the caller on the server; a refusal
/// arrives as an empty presence and no messages. Signals are at most once:
/// anything that must survive belongs in a live table and a live query.
#[track_caller]
pub fn use_channel<C>(args: impl Fn() -> C + Send + Sync + 'static) -> ChannelHandle<C>
where
	C: Channel,
{
	let members = RwSignal::new(Vec::new());
	let signals = RwSignal::new(Vec::new());
	let key = StoredValue::new(None::<String>);

	if live_here() {
		let args = Arc::new(args);
		Effect::new_isomorphic(move |_| {
			let args = args();
			// A service's channel is joined over that service's connection.
			let Some(live) = client_for(C::SERVICE) else {
				return;
			};
			if let Some(previous) = key.get_value() {
				live.leave(&previous);
			}

			let (joined, mut events) = live.join(args, None);
			key.set_value(Some(joined));
			Executor::spawn_local(async move {
				while let Some(event) = events.next().await {
					match event {
						ChannelEvent::Presence(next) => members.set(next),
						ChannelEvent::Signal { message, .. } => {
							push_signal::<C>(signals, message);
						}
						ChannelEvent::Error(_) => {}
					}
				}
			});
		});
	}

	ChannelHandle {
		key,
		members,
		signals,
	}
}

/// Keeps the newest 100 signals, oldest first.
fn push_signal<C: Channel>(signals: RwSignal<Vec<C::Message>>, message: Value) {
	let Ok(message) = serde_json::from_value::<C::Message>(message) else {
		return;
	};
	signals.update(|list| {
		if list.len() >= 100 {
			list.remove(0);
		}

		list.push(message);
	});
}

/// Query scope for [`use_live`]: shares the exact same cache bucket name
/// (`rpc:<name>`) as [`query_scope`](super::query_scope), marks entries static
/// while the socket pushes updates, and awaits the socket's initial `Done`
/// frame instead of issuing a redundant HTTP POST when the connection is live.
fn live_query_scope<Q>() -> QueryScope<Args<Q>, Q::Output, FnError>
where
	Q: Operation,
	Q::Output: Clone,
{
	QueryScope::new(fetch_live_or_http)
		.with_name(&super::scope_name(Q::SERVICE, Q::NAME))
		.with_final_errors(super::turned_down)
		.with_stale_time(StaleTime::Static)
		.with_ssr()
		.with_ssr_errors()
}

/// Fetches a live query over the already-open live subscription when possible,
/// avoiding a duplicate HTTP round-trip on cold opens, and falls back to the
/// ordinary HTTP/in-process client while connecting or offline.
fn fetch_live_or_http<Q>(args: Args<Q>) -> BoxFuture<'static, Result<Q::Output, FnError>>
where
	Q: Operation,
	Q::Output: Clone,
{
	if let Some(live) = client_for(Q::SERVICE)
		&& live.status().is_live()
	{
		let work = async move {
			let canonical = args.as_json().to_owned();
			let shared = live
				.await_shared_initial_keyed(Q::NAME, canonical, move || {
					serde_json::to_value(args.get())
				})
				.await?;
			shared
				.decode::<Q::Output>()
				.map_err(|error| FnError::Decode(format!("the result of `{}`: {error}", Q::NAME)))
		};

		#[cfg(all(target_arch = "wasm32", any(feature = "web", feature = "guest")))]
		return Box::pin(send_wrapper::SendWrapper::new(work));

		#[cfg(not(all(target_arch = "wasm32", any(feature = "web", feature = "guest"))))]
		return Box::pin(work);
	}

	Box::pin(super::call(args.into_inner()))
}

/// A live query: the same cached query [`use_rpc_query`] returns, kept
/// current from the socket.
///
/// Multiple components watching the same query and arguments share one
/// underlying server subscription and one shadow value. When the socket is
/// already live, initial data arrives directly from the subscription without a
/// duplicate HTTP request; while connecting, offline, or during server
/// rendering, it falls back to [`use_rpc_query`].
#[track_caller]
pub fn use_live<Q>(args: impl Fn() -> Q + Send + Sync + 'static) -> QueryHandle<Q::Output, FnError>
where
	Q: Operation,
	Q::Output: Clone,
{
	if !live_here() {
		return use_rpc_query(args);
	}

	let key = ArcMemo::new(move |_| Args::new(args()));
	let cache: QueryClient = use_query_client();
	let scope = live_query_scope::<Q>();

	// Register the shared subscription effect before `use_query` so the
	// `SharedSub` is open synchronously and `live_query_scope`'s fetch
	// piggybacks on its initial `Done` frame instead of calling HTTP.
	let effect_key = key.clone();
	let effect_scope = scope.clone();
	let effect_cache = cache.clone();
	Effect::new_isomorphic(move |_| {
		let key = effect_key.get();
		// A service's query is watched over that service's connection.
		let Some(live) = client_for(Q::SERVICE) else {
			return;
		};
		let canonical = key.as_json().to_owned();
		let args_key = key.clone();
		let cache = effect_cache.clone();
		let scope = effect_scope.clone();
		subscribe_shared_in_owner(
			live,
			Q::NAME,
			canonical,
			move || serde_json::to_value(args_key.get()).ok(),
			move |update| match update {
				SharedUpdate::Value(shared) => {
					if let Ok(output) = shared.decode::<Q::Output>() {
						cache.set_query_data(&scope, key.clone(), output);
					}
				}
				SharedUpdate::Err(error) => {
					cache.set_query_error(&scope, key.clone(), fn_error(error));
				}
			},
		);
	});

	use_query(scope, move || key.get())
}

/// Attaches a listener to a deduplicated shared subscription and detaches
/// both the listener and its buffered updates when the current reactive owner
/// cleans up.
fn subscribe_shared_in_owner(
	live: &LiveClient,
	query: &'static str,
	canonical: String,
	make_args: impl FnOnce() -> Option<Value>,
	apply: impl Fn(SharedUpdate) + 'static,
) {
	let Some((guard, mut updates)) = live.subscribe_shared_with_key(query, canonical, make_args)
	else {
		return;
	};
	let (abort, registration) = AbortHandle::new_pair();
	on_cleanup(move || {
		abort.abort();
		drop(guard);
	});
	Executor::spawn_local(async move {
		let _ = Abortable::new(
			async move {
				while let Some(update) = updates.next().await {
					apply(update);
				}
			},
			registration,
		)
		.await;
	});
}

/// Stops both the remote subscription and buffered local updates when the
/// current owner is cleaned up, including when an effect changes its key.
#[cfg(test)]
fn subscribe_in_owner(
	live: &LiveClient,
	query: &'static str,
	args: Value,
	apply: impl Fn(Update) + 'static,
) -> u32 {
	let (id, mut updates) = live.subscribe(query, args);
	let (abort, registration) = AbortHandle::new_pair();
	let cleanup = LiveClient {
		inner: Arc::clone(&live.inner),
	};
	on_cleanup(move || {
		abort.abort();
		cleanup.unsubscribe(id);
	});
	Executor::spawn_local(async move {
		let _ = Abortable::new(
			async move {
				while let Some(update) = updates.next().await {
					apply(update);
				}
			},
			registration,
		)
		.await;
	});
	id
}

/// The `leptoskit_query` scope of a mutation or an action sent over the
/// live connection, named `rpc:<name>` like
/// [`mutation_scope`](super::mutation_scope). Its call resolves once the
/// connection has applied the transition that includes its writes, so the
/// screen's live queries already show them when `on_success` runs.
///
/// A mutation goes with a fresh idempotency key, which a reconnect resends;
/// an action is never sent twice. Without a live connection, as while the
/// server renders, it is the ordinary call.
pub fn live_mutation_scope<M>() -> MutationScope<M, M::Output, FnError>
where
	M: Operation,
	M::Output: Clone,
{
	MutationScope::new(|op: M| send_live(op)).with_name(&super::scope_name(M::SERVICE, M::NAME))
}

/// A mutation, ready to run from a screen over the live connection: the
/// same handle as [`use_mutation`](leptoskit_query::use_mutation), whose
/// result arrives once the screen shows the write.
///
/// ```ignore
/// let send = use_live_mutation::<SendMessage>();
/// send.mutate(SendMessage { channel, body });
/// // When it resolves, `use_live(Messages { channel, … })` already has it.
/// ```
#[track_caller]
pub fn use_live_mutation<M>() -> MutationHandle<M, M::Output, FnError>
where
	M: Operation,
	M::Output: Clone,
{
	use_mutation(live_mutation_scope::<M>())
}

/// An action, ready to run from a screen over the live connection, as
/// [`use_live_mutation`] runs a mutation.
#[track_caller]
pub fn use_live_action<A>() -> MutationHandle<A, A::Output, FnError>
where
	A: Operation,
	A::Output: Clone,
{
	use_mutation(live_mutation_scope::<A>())
}

/// Sends a mutation over the live connection while it carries calls, and
/// as an ordinary call otherwise: what
/// [`mutation_scope`](super::mutation_scope) runs.
pub(crate) fn send_or_call<M: Operation>(op: M) -> BoxFuture<'static, Result<M::Output, FnError>> {
	match client_for(M::SERVICE) {
		Some(live) if live.carries_calls() => send_live(op),
		_ => Box::pin(super::call(op)),
	}
}

/// Sends `op` over the live connection, or as an ordinary call without one.
fn send_live<M: Operation>(op: M) -> BoxFuture<'static, Result<M::Output, FnError>> {
	let Some(live) = client_for(M::SERVICE) else {
		return Box::pin(super::call(op));
	};

	let arguments = match serde_json::to_value(&op) {
		Ok(arguments) => arguments,
		Err(error) => {
			return Box::pin(std::future::ready(Err(FnError::Invalid(format!(
				"the arguments aren't JSON: {error}"
			)))));
		}
	};

	let work = async move {
		let value = if M::KIND == crate::Kind::Action {
			live.act(M::NAME, arguments).await?
		} else {
			let key = super::keys::new_key().await;
			live.mutate(M::NAME, arguments, Some(key)).await?
		};

		serde_json::from_value(value)
			.map_err(|error| FnError::Decode(format!("the result of `{}`: {error}", M::NAME)))
	};

	#[cfg(all(target_arch = "wasm32", any(feature = "web", feature = "guest")))]
	return Box::pin(send_wrapper::SendWrapper::new(work));

	#[cfg(not(all(target_arch = "wasm32", any(feature = "web", feature = "guest"))))]
	Box::pin(work)
}

#[cfg(test)]
mod tests {
	use std::collections::VecDeque;
	use std::sync::Once;

	use serde_json::json;
	use tokio::sync::Notify;

	use super::*;

	#[tokio::test]
	async fn an_unavailable_retry_timer_waits_for_new_work() {
		let (sender, commands) = mpsc::unbounded();
		let mut commands = commands.peekable();
		let waiting = wait_for_retry_command(&mut commands);
		futures::pin_mut!(waiting);
		assert!(waiting.as_mut().now_or_never().is_none());
		sender.unbounded_send(Command::Unsubscribe(1)).unwrap();
		sender.unbounded_send(Command::Cancel(1)).unwrap();
		assert!(waiting.as_mut().now_or_never().is_none());

		sender.unbounded_send(Command::Subscribe(2)).unwrap();
		assert!(waiting.await);
	}

	#[tokio::test]
	async fn closing_retry_commands_stops_the_wait() {
		let (sender, commands) = mpsc::unbounded();
		let mut commands = commands.peekable();
		drop(sender);
		assert!(!wait_for_retry_command(&mut commands).await);
	}

	static START: Once = Once::new();

	fn start() {
		START.call_once(|| {
			Executor::init_tokio();
		});
	}

	/// A socket whose two ends the test drives.
	#[derive(Clone, Default)]
	struct Memory {
		sent: Arc<Mutex<Vec<String>>>,
		incoming: Arc<Mutex<VecDeque<String>>>,
		wake: Arc<Notify>,
		written: Arc<Notify>,
		/// Drops the open connection, once.
		drop: Arc<AtomicBool>,
		connects: Arc<AtomicU32>,
	}

	impl Memory {
		fn drop_connection(&self) {
			self.drop.store(true, Ordering::Relaxed);
		}

		fn server_says(&self, frame: &ServerFrame) {
			self.incoming
				.lock()
				.unwrap()
				.push_back(serde_json::to_string(frame).unwrap());
			self.wake.notify_waiters();
		}

		async fn next_sent(&self) -> ClientFrame {
			for _ in 0..400 {
				let text = {
					let mut sent = self.sent.lock().unwrap();
					if sent.is_empty() {
						None
					} else {
						Some(sent.remove(0))
					}
				};

				if let Some(text) = text {
					return serde_json::from_str(&text).unwrap();
				}

				tokio::time::sleep(Duration::from_millis(5)).await;
			}

			panic!("the client sent nothing");
		}
	}

	impl Transport for Memory {
		fn connect(&self) -> BoxFuture<'static, Result<Box<dyn Connection>, String>> {
			self.connects.fetch_add(1, Ordering::Relaxed);
			let this = self.clone();
			Box::pin(async move { Ok(Box::new(this) as Box<dyn Connection>) })
		}
	}

	/// A WebSocket the network never lets through.
	#[derive(Clone, Default)]
	struct Refused {
		attempts: Arc<AtomicU32>,
	}

	impl Transport for Refused {
		fn connect(&self) -> BoxFuture<'static, Result<Box<dyn Connection>, String>> {
			self.attempts.fetch_add(1, Ordering::Relaxed);
			Box::pin(std::future::ready(Err("the upgrade failed".to_owned())))
		}
	}

	/// The upgrade succeeds, but writing the hello fails.
	#[derive(Clone, Default)]
	struct HandshakeRefused(Arc<Mutex<Vec<std::time::Instant>>>);

	impl Transport for HandshakeRefused {
		fn connect(&self) -> BoxFuture<'static, Result<Box<dyn Connection>, String>> {
			self.0.lock().unwrap().push(std::time::Instant::now());
			let this = self.clone();
			Box::pin(async move { Ok(Box::new(this) as Box<dyn Connection>) })
		}
	}

	impl Connection for HandshakeRefused {
		fn send(&self, _: String) -> BoxFuture<'static, Result<(), String>> {
			Box::pin(async {
				// Let the assertion run even if a regression removes the
				// backoff.
				tokio::task::yield_now().await;
				Err("the hello failed".to_owned())
			})
		}

		fn next(&self) -> BoxFuture<'static, Result<Option<String>, String>> {
			Box::pin(std::future::pending())
		}
	}

	#[tokio::test]
	async fn a_failed_handshake_waits_before_connecting_again() {
		start();
		tokio::task::LocalSet::new()
			.run_until(async {
				let socket = HandshakeRefused::default();
				let _client = LiveClient::new(&ClientConfig::new(), Arc::new(socket.clone()));
				tokio::time::timeout(Duration::from_secs(5), async {
					while socket.0.lock().unwrap().len() < 2 {
						tokio::time::sleep(Duration::from_millis(5)).await;
					}
				})
				.await
				.expect("a failed handshake should eventually reconnect");
				let attempts = socket.0.lock().unwrap();
				assert!(
					attempts[1].duration_since(attempts[0]) >= Duration::from_millis(BACKOFF_START)
				);
			})
			.await;
	}

	impl Connection for Memory {
		fn send(&self, text: String) -> BoxFuture<'static, Result<(), String>> {
			self.sent.lock().unwrap().push(text);
			self.written.notify_waiters();
			Box::pin(std::future::ready(Ok(())))
		}

		fn next(&self) -> BoxFuture<'static, Result<Option<String>, String>> {
			let this = self.clone();
			Box::pin(async move {
				loop {
					if this.drop.swap(false, Ordering::Relaxed) {
						return Ok(None);
					}

					if let Some(text) = this.incoming.lock().unwrap().pop_front() {
						return Ok(Some(text));
					}

					tokio::time::sleep(Duration::from_millis(5)).await;
				}
			})
		}
	}

	#[tokio::test]
	async fn owner_cleanup_unsubscribes_and_discards_buffered_updates() {
		start();
		tokio::task::LocalSet::new()
			.run_until(async {
				let socket = Memory::default();
				let client = LiveClient::new(&ClientConfig::new(), Arc::new(socket.clone()));
				let owner = Owner::new();
				let applied = Arc::new(Mutex::new(Vec::new()));
				let values = Arc::clone(&applied);
				let id = owner.with(|| {
					subscribe_in_owner(&client, "notes", json!({}), move |update| {
						values.lock().unwrap().push(update);
					})
				});
				assert!(matches!(
					socket.next_sent().await,
					ClientFrame::Hello { .. }
				));
				assert!(
					matches!(socket.next_sent().await, ClientFrame::Sub { id: sent, .. } if sent == id)
				);
				let sender = client.inner.subscribers().get(&id).unwrap().sender.clone();
				sender.unbounded_send(Update::Ok(json!("first"))).unwrap();
				tokio::task::yield_now().await;
				assert_eq!(*applied.lock().unwrap(), vec![Update::Ok(json!("first"))]);

				// An already queued result must not populate a replacement
				// screen's cache.
				sender
					.unbounded_send(Update::Ok(json!("old account")))
					.unwrap();
				owner.cleanup();
				assert!(!client.inner.subscribers().contains_key(&id));
				let frame = socket.next_sent().await;
				assert!(
					matches!(frame, ClientFrame::Unsub { id: sent } if sent == id),
					"the cleanup sent {frame:?}"
				);
				assert_eq!(*applied.lock().unwrap(), vec![Update::Ok(json!("first"))]);
				assert!(sender.unbounded_send(Update::Ok(json!("late"))).is_err());
			})
			.await;
	}

	#[tokio::test]
	async fn a_subscription_made_before_the_connection_opens_is_sent_once() {
		start();
		tokio::task::LocalSet::new()
			.run_until(async {
				let socket = Memory::default();
				let client = LiveClient::new(&ClientConfig::new(), Arc::new(socket.clone()));
				let (id, _updates) = client.subscribe("notes", json!({}));
				assert!(matches!(
					socket.next_sent().await,
					ClientFrame::Hello { .. }
				));
				assert!(
					matches!(socket.next_sent().await, ClientFrame::Sub { id: sent, .. } if sent == id)
				);

				// The handshake sent the subscription, so the command that
				// woke the connection doesn't send it a second time.
				assert!(
					tokio::time::timeout(Duration::from_millis(50), socket.next_sent())
						.await
						.is_err(),
					"a queued subscribe sent a duplicate frame"
				);
			})
			.await;
	}

	#[tokio::test]
	async fn a_subscription_takes_its_first_value_and_then_its_patches() {
		start();
		let local = tokio::task::LocalSet::new();
		local
			.run_until(async {
				let socket = Memory::default();
				let client = LiveClient::new(&ClientConfig::new(), Arc::new(socket.clone()));

				assert!(matches!(
					socket.next_sent().await,
					ClientFrame::Hello { resume: None }
				));

				let (id, mut updates) = client.subscribe("messages", json!({ "limit": 2 }));
				assert!(matches!(
					socket.next_sent().await,
					ClientFrame::Sub { id: sent, .. } if sent == id
				));

				socket.server_says(&ServerFrame::Done {
					request: id,
					ok: Some(json!([{ "id": "a", "body": "one" }])),
					err: None,
					version: 0,
				});
				assert_eq!(
					tokio::time::timeout(Duration::from_secs(2), updates.next())
						.await
						.unwrap()
						.unwrap(),
					Update::Ok(json!([{ "id": "a", "body": "one" }]))
				);

				socket.server_says(&ServerFrame::Transition(Transition {
					from: 0,
					to: 1,
					updates: vec![crate::live::SubscriptionUpdate {
						id,
						update: Update::Patch(crate::live::Patch {
							remove: vec![],
							upsert: vec![crate::live::Upsert {
								at: 0,
								value: json!({ "id": "a", "body": "two" }),
							}],
							..crate::live::Patch::default()
						}),
					}],
					full: false,
				}));
				assert_eq!(
					tokio::time::timeout(Duration::from_secs(2), updates.next())
						.await
						.unwrap()
						.unwrap(),
					Update::Patch(crate::live::Patch {
						remove: vec![],
						upsert: vec![crate::live::Upsert {
							at: 0,
							value: json!({ "id": "a", "body": "two" }),
						}],
						..crate::live::Patch::default()
					})
				);
				assert_eq!(client.version(), 1);
			})
			.await;
	}

	#[derive(Clone, serde::Deserialize, serde::Serialize)]
	struct Room {
		id: u32,
	}

	impl Channel for Room {
		type Message = String;
		type Presence = ();

		const NAME: &'static str = "room";
	}

	#[tokio::test]
	async fn a_channel_joins_sends_and_reads_presence() {
		start();
		let local = tokio::task::LocalSet::new();
		local
			.run_until(async {
				let socket = Memory::default();
				let client = LiveClient::new(&ClientConfig::new(), Arc::new(socket.clone()));
				assert!(matches!(
					socket.next_sent().await,
					ClientFrame::Hello { .. }
				));

				let (key, mut events) = client.join(Room { id: 7 }, None);
				let ClientFrame::Join {
					channel,
					name,
					args,
					state,
				} = socket.next_sent().await
				else {
					panic!("the join is sent");
				};
				assert_eq!(channel, key);
				assert_eq!(name, "room");
				assert_eq!(args, json!({ "id": 7 }));
				assert_eq!(state, json!(null));

				socket.server_says(&ServerFrame::Presence {
					channel: key.clone(),
					members: vec![PresenceMember {
						id: "ada".into(),
						state: json!({ "name": "Ada" }),
					}],
				});
				assert_eq!(
					tokio::time::timeout(Duration::from_secs(2), events.next())
						.await
						.unwrap()
						.unwrap(),
					ChannelEvent::Presence(vec![PresenceMember {
						id: "ada".into(),
						state: json!({ "name": "Ada" }),
					}])
				);

				client.signal::<Room>(&key, &"typing".to_owned());
				let ClientFrame::Signal {
					channel, message, ..
				} = socket.next_sent().await
				else {
					panic!("the signal is sent");
				};
				assert_eq!(channel, key);
				assert_eq!(message, json!("typing"));

				socket.server_says(&ServerFrame::Signal {
					channel: key.clone(),
					from: Some("grace".into()),
					message: json!("hi"),
				});
				assert_eq!(
					tokio::time::timeout(Duration::from_secs(2), events.next())
						.await
						.unwrap()
						.unwrap(),
					ChannelEvent::Signal {
						from: Some("grace".into()),
						message: json!("hi"),
					}
				);

				client.leave(&key);
				assert!(matches!(
					socket.next_sent().await,
					ClientFrame::Leave { .. }
				));
			})
			.await;
	}

	fn transition(to: u64) -> ServerFrame {
		ServerFrame::Transition(Transition {
			from: 0,
			to,
			updates: Vec::new(),
			full: false,
		})
	}

	#[tokio::test]
	async fn a_mutation_resolves_once_a_transition_reaches_its_commit() {
		start();
		let local = tokio::task::LocalSet::new();
		local
			.run_until(async {
				let socket = Memory::default();
				let client = LiveClient::new(&ClientConfig::new(), Arc::new(socket.clone()));
				assert!(matches!(
					socket.next_sent().await,
					ClientFrame::Hello { .. }
				));

				let answer = client.mutate("send", json!({ "body": "hi" }), Some("key".into()));
				let ClientFrame::Mutate { request, .. } = socket.next_sent().await else {
					panic!("the mutation is sent");
				};
				socket.server_says(&ServerFrame::Done {
					request,
					ok: Some(json!("0190")),
					err: None,
					version: 3,
				});

				// Answered, but the client hasn't applied version 3 yet.
				let answer = tokio::task::spawn_local(answer);
				tokio::time::sleep(Duration::from_millis(50)).await;
				assert!(!answer.is_finished());
				assert_eq!(client.version(), 0);

				socket.server_says(&transition(2));
				tokio::time::sleep(Duration::from_millis(50)).await;
				assert!(!answer.is_finished());

				socket.server_says(&transition(3));
				let value = tokio::time::timeout(Duration::from_secs(2), answer)
					.await
					.unwrap()
					.unwrap()
					.unwrap();
				assert_eq!(value, json!("0190"));
				assert_eq!(client.version(), 3);
			})
			.await;
	}

	#[tokio::test]
	async fn a_split_transition_releases_a_mutation_only_after_its_final_chunk() {
		start();
		tokio::task::LocalSet::new()
			.run_until(async {
				let socket = Memory::default();
				let client = LiveClient::new(&ClientConfig::new(), Arc::new(socket.clone()));
				let _ = socket.next_sent().await;
				let (first, mut first_values) = client.subscribe("first", json!({}));
				let _ = socket.next_sent().await;
				let (second, mut second_values) = client.subscribe("second", json!({}));
				let _ = socket.next_sent().await;
				let mut answer = Box::pin(client.mutate("both", json!({}), None));
				let ClientFrame::Mutate { request, .. } = socket.next_sent().await else {
					panic!("the mutation is sent");
				};
				socket.server_says(&ServerFrame::Done {
					request,
					ok: Some(json!("saved")),
					err: None,
					version: 9,
				});
				let chunk = |id, to| {
					ServerFrame::Transition(Transition {
						from: 0,
						to,
						full: true,
						updates: vec![crate::live::SubscriptionUpdate {
							id,
							update: Update::Ok(json!(id)),
						}],
					})
				};
				socket.server_says(&chunk(first, 0));
				assert_eq!(
					tokio::time::timeout(Duration::from_secs(2), first_values.next())
						.await
						.unwrap()
						.unwrap(),
					Update::Ok(json!(first))
				);
				assert_eq!(client.version(), 0);
				assert!(
					answer.as_mut().now_or_never().is_none(),
					"an incomplete transition cannot satisfy read-your-writes"
				);
				socket.server_says(&chunk(second, 9));
				assert_eq!(
					tokio::time::timeout(Duration::from_secs(2), second_values.next())
						.await
						.unwrap()
						.unwrap(),
					Update::Ok(json!(second))
				);
				assert_eq!(
					tokio::time::timeout(Duration::from_secs(2), answer)
						.await
						.unwrap()
						.unwrap(),
					json!("saved")
				);
				assert_eq!(client.version(), 9);
			})
			.await;
	}

	#[tokio::test]
	async fn a_mutation_the_client_already_holds_resolves_at_once() {
		start();
		let local = tokio::task::LocalSet::new();
		local
			.run_until(async {
				let socket = Memory::default();
				let client = LiveClient::new(&ClientConfig::new(), Arc::new(socket.clone()));
				let _ = socket.next_sent().await;
				socket.server_says(&transition(4));
				tokio::time::sleep(Duration::from_millis(30)).await;

				let answer = client.mutate("noop", json!({}), None);
				let ClientFrame::Mutate { request, .. } = socket.next_sent().await else {
					panic!("the mutation is sent");
				};
				socket.server_says(&ServerFrame::Done {
					request,
					ok: Some(json!(null)),
					err: None,
					version: 4,
				});
				let value = tokio::time::timeout(Duration::from_secs(2), answer)
					.await
					.unwrap()
					.unwrap();
				assert_eq!(value, json!(null));
			})
			.await;
	}

	#[tokio::test]
	async fn a_failed_mutation_resolves_without_waiting() {
		start();
		let local = tokio::task::LocalSet::new();
		local
			.run_until(async {
				let socket = Memory::default();
				let client = LiveClient::new(&ClientConfig::new(), Arc::new(socket.clone()));
				let _ = socket.next_sent().await;

				let answer = client.mutate("send", json!({}), None);
				let ClientFrame::Mutate { request, .. } = socket.next_sent().await else {
					panic!("the mutation is sent");
				};
				socket.server_says(&ServerFrame::Done {
					request,
					ok: None,
					err: Some(WireError {
						status: 400,
						message: "no body".into(),
						code: None,
						retry_after: None,
					}),
					version: 9,
				});
				let error = tokio::time::timeout(Duration::from_secs(2), answer)
					.await
					.unwrap()
					.unwrap_err();
				assert_eq!(error, FnError::Invalid("no body".into()));
			})
			.await;
	}

	#[tokio::test]
	async fn an_action_resolves_once_its_writes_arrive() {
		start();
		let local = tokio::task::LocalSet::new();
		local
			.run_until(async {
				let socket = Memory::default();
				let client = LiveClient::new(&ClientConfig::new(), Arc::new(socket.clone()));
				let _ = socket.next_sent().await;

				let answer =
					tokio::task::spawn_local(client.act("summarize", json!({ "channel": 1 })));
				let ClientFrame::Act {
					request,
					name,
					args,
				} = socket.next_sent().await
				else {
					panic!("the action is sent");
				};
				assert_eq!(name, "summarize");
				assert_eq!(args, json!({ "channel": 1 }));
				socket.server_says(&ServerFrame::Done {
					request,
					ok: Some(json!("a summary")),
					err: None,
					version: 2,
				});
				tokio::time::sleep(Duration::from_millis(50)).await;
				assert!(!answer.is_finished());

				socket.server_says(&transition(2));
				let value = tokio::time::timeout(Duration::from_secs(2), answer)
					.await
					.unwrap()
					.unwrap()
					.unwrap();
				assert_eq!(value, json!("a summary"));
			})
			.await;
	}

	#[tokio::test]
	async fn an_action_on_a_dropped_connection_fails_rather_than_running_twice() {
		start();
		let local = tokio::task::LocalSet::new();
		local
			.run_until(async {
				let socket = Memory::default();
				let client = LiveClient::new(&ClientConfig::new(), Arc::new(socket.clone()));
				let _ = socket.next_sent().await;

				let answer = client.act("charge", json!({}));
				assert!(matches!(socket.next_sent().await, ClientFrame::Act { .. }));
				socket.drop_connection();
				let error = tokio::time::timeout(Duration::from_secs(2), answer)
					.await
					.unwrap()
					.unwrap_err();
				assert!(matches!(error, FnError::Network(_)), "{error:?}");

				// The reconnect doesn't send it again.
				assert!(matches!(
					socket.next_sent().await,
					ClientFrame::Hello { .. }
				));
				tokio::time::sleep(Duration::from_millis(50)).await;
				assert!(socket.sent.lock().unwrap().is_empty());
			})
			.await;
	}

	#[tokio::test]
	async fn a_reconnect_resumes_from_the_last_version_with_what_it_holds() {
		start();
		let local = tokio::task::LocalSet::new();
		local
			.run_until(async {
				let socket = Memory::default();
				let client = LiveClient::new(&ClientConfig::new(), Arc::new(socket.clone()));
				let _ = socket.next_sent().await;

				let (held, _updates) = client.subscribe("messages", json!({ "limit": 2 }));
				let _ = socket.next_sent().await;
				socket.server_says(&ServerFrame::Done {
					request: held,
					ok: Some(json!([])),
					err: None,
					version: 0,
				});
				socket.server_says(&transition(5));
				tokio::time::sleep(Duration::from_millis(30)).await;

				// Subscribed while the answer hasn't come: subscribed again.
				let (waiting, _pending) = client.subscribe("tags", json!({}));
				let _ = socket.next_sent().await;

				socket.drop_connection();
				let ClientFrame::Hello {
					resume: Some(resume),
				} = socket.next_sent().await
				else {
					panic!("the reconnect says hello first");
				};
				assert_eq!(resume.version, 5);
				assert_eq!(
					resume.queries,
					[ResumeQuery {
						id: held,
						query: "messages".into(),
						args: json!({ "limit": 2 }),
					}]
				);
				let ClientFrame::Sub { id, query, .. } = socket.next_sent().await else {
					panic!("the subscription without a value subscribes again");
				};
				assert_eq!(id, waiting);
				assert_eq!(query, "tags");
				assert_eq!(client.version(), 5);
			})
			.await;
	}

	#[tokio::test]
	async fn two_failed_upgrades_fall_back_to_server_sent_events() {
		start();
		let local = tokio::task::LocalSet::new();
		local
			.run_until(async {
				let socket = Refused::default();
				let events = Memory::default();
				let transport = Fallback::new(Arc::new(socket.clone()), Arc::new(events.clone()));
				let client = LiveClient::new(&ClientConfig::new(), Arc::new(transport));

				// The same session over the second transport.
				assert!(matches!(
					events.next_sent().await,
					ClientFrame::Hello { .. }
				));
				assert_eq!(socket.attempts.load(Ordering::Relaxed), 2);

				let (id, mut updates) = client.subscribe("messages", json!({}));
				assert!(matches!(
					events.next_sent().await,
					ClientFrame::Sub { id: sent, .. } if sent == id
				));
				events.server_says(&ServerFrame::Done {
					request: id,
					ok: Some(json!([])),
					err: None,
					version: 0,
				});
				assert_eq!(
					tokio::time::timeout(Duration::from_secs(2), updates.next())
						.await
						.unwrap()
						.unwrap(),
					Update::Ok(json!([]))
				);

				// It stays there: a dropped stream reconnects over events.
				events.drop_connection();
				assert!(matches!(
					events.next_sent().await,
					ClientFrame::Hello { .. }
				));
				assert_eq!(socket.attempts.load(Ordering::Relaxed), 2);
				assert_eq!(events.connects.load(Ordering::Relaxed), 2);
			})
			.await;
	}

	#[tokio::test]
	async fn one_failed_upgrade_tries_the_socket_again() {
		let socket = Refused::default();
		let events = Memory::default();
		let transport = Fallback::new(Arc::new(socket.clone()), Arc::new(events.clone()));

		assert!(transport.connect().await.is_err());
		assert_eq!(events.connects.load(Ordering::Relaxed), 0);
		assert!(transport.connect().await.is_ok());
		assert_eq!(events.connects.load(Ordering::Relaxed), 1);
		assert_eq!(socket.attempts.load(Ordering::Relaxed), 2);
	}
	#[derive(Clone, Default)]
	struct Refreshing(Arc<Mutex<bool>>);

	impl Credentials for Refreshing {
		fn authorization(&self) -> BoxFuture<'_, Result<Option<String>, FnError>> {
			let refreshed = *lock(&self.0);
			Box::pin(async move {
				Ok(Some(format!(
					"Bearer {}",
					if refreshed { "new" } else { "old" }
				)))
			})
		}

		fn refused(&self, sent: Option<String>) -> BoxFuture<'_, Result<bool, FnError>> {
			assert_eq!(sent.as_deref(), Some("Bearer old"));
			*lock(&self.0) = true;
			Box::pin(std::future::ready(Ok(true)))
		}
	}

	#[tokio::test]
	async fn expiring_credentials_are_refreshed_on_the_open_connection() {
		start();
		tokio::task::LocalSet::new()
			.run_until(async {
				let socket = Memory::default();
				let _client = LiveClient::new(
					&ClientConfig::new().credentials(Refreshing::default()),
					Arc::new(socket.clone()),
				);
				assert!(
					matches!(socket.next_sent().await, ClientFrame::Auth { token } if token == "old")
				);
				assert!(matches!(
					socket.next_sent().await,
					ClientFrame::Hello { .. }
				));
				socket.server_says(&ServerFrame::AuthStatus {
					refused: false,
					expiring: true,
				});
				assert!(
					matches!(socket.next_sent().await, ClientFrame::Auth { token } if token == "new")
				);
				assert_eq!(socket.connects.load(Ordering::Relaxed), 1);
			})
			.await;
	}

	#[tokio::test]
	async fn refused_credentials_fail_pending_calls_and_forget_resume_values() {
		start();
		tokio::task::LocalSet::new()
			.run_until(async {
				let socket = Memory::default();
				let client = LiveClient::new(&ClientConfig::new(), Arc::new(socket.clone()));
				let _ = socket.next_sent().await;
				let (id, mut values) = client.subscribe("private_notes", json!({}));
				let _ = socket.next_sent().await;
				socket.server_says(&ServerFrame::Done {
					request: id,
					ok: Some(json!(["private"])),
					err: None,
					version: 0,
				});
				assert_eq!(values.next().await, Some(Update::Ok(json!(["private"]))));
				let answer = tokio::task::spawn_local(client.mutate(
					"post",
					json!({}),
					Some("key".to_owned()),
				));
				assert!(matches!(
					socket.next_sent().await,
					ClientFrame::Mutate { .. }
				));
				socket.server_says(&ServerFrame::AuthStatus {
					refused: true,
					expiring: false,
				});
				assert!(matches!(
					values.next().await,
					Some(Update::Err(WireError { status: 401, .. }))
				));
				assert!(
					tokio::time::timeout(Duration::from_secs(2), answer)
						.await
						.unwrap()
						.unwrap()
						.is_err()
				);
				assert_eq!(client.status().queued, 0);
				let ClientFrame::Hello { resume } = socket.next_sent().await else {
					panic!("a fresh handshake");
				};
				assert!(
					resume.is_none_or(|resume| resume.queries.is_empty()),
					"old private values must not resume under another identity"
				);
			})
			.await;
	}
	#[tokio::test]
	async fn reconnecting_during_reauthentication_does_not_resume_the_previous_identity() {
		start();
		tokio::task::LocalSet::new()
			.run_until(async {
				let socket = Memory::default();
				let credentials = Refreshing::default();
				let client = LiveClient::new(
					&ClientConfig::new().credentials(credentials.clone()),
					Arc::new(socket.clone()),
				);
				let _ = socket.next_sent().await;
				let _ = socket.next_sent().await;
				socket.server_says(&ServerFrame::AuthStatus {
					refused: false,
					expiring: false,
				});
				let (id, mut values) = client.subscribe("private_notes", json!({}));
				let _ = socket.next_sent().await;
				socket.server_says(&ServerFrame::Done {
					request: id,
					ok: Some(json!(["old"])),
					err: None,
					version: 0,
				});
				let _ = values.next().await;
				*lock(&credentials.0) = true;
				client.reauthenticate();
				assert!(
					matches!(socket.next_sent().await, ClientFrame::Auth { token } if token == "new")
				);
				client.reauthenticate();
				assert!(
					matches!(socket.next_sent().await, ClientFrame::Auth { token } if token == "new")
				);
				// Only the first of these two auth frames has been
				// acknowledged.
				dispatch(
					&client.inner,
					&serde_json::to_string(&ServerFrame::AuthStatus {
						refused: false,
						expiring: false,
					})
					.unwrap(),
				);
				// A frame queued before the server received auth still belongs
				// to the previous identity, even if it arrives after we sent
				// it.
				dispatch(
					&client.inner,
					&serde_json::to_string(&ServerFrame::Transition(Transition {
						from: 0,
						to: 1,
						full: true,
						updates: vec![crate::live::SubscriptionUpdate {
							id,
							update: Update::Ok(json!(["old queued result"])),
						}],
					}))
					.unwrap(),
				);
				socket.drop_connection();
				socket.wake.notify_waiters();
				assert!(
					matches!(socket.next_sent().await, ClientFrame::Auth { token } if token == "new")
				);
				let ClientFrame::Hello {
					resume: Some(resume),
				} = socket.next_sent().await
				else {
					panic!("a fresh hello");
				};
				assert_eq!(resume.queries.len(), 0);
			})
			.await;
	}

	/// Event-driven (zero-polling) fault-injection transport for deterministic
	/// `tokio::time::pause()` resilience tests.
	#[derive(Clone, Default)]
	struct FaultTransport {
		state: Arc<Mutex<FaultState>>,
	}

	#[derive(Default)]
	struct FaultState {
		connects: Vec<tokio::time::Instant>,
		connect_delay: Duration,
		fail_connects: bool,
		handles: Vec<FaultConnHandle>,
		connect_notify: Arc<Notify>,
	}

	#[derive(Clone)]
	struct FaultConnHandle {
		sent_rx: Arc<tokio::sync::Mutex<tokio::sync::mpsc::UnboundedReceiver<String>>>,
		sent_log: Arc<Mutex<Vec<ClientFrame>>>,
		incoming_tx: tokio::sync::mpsc::UnboundedSender<Option<String>>,
		silent: Arc<AtomicBool>,
	}

	impl FaultConnHandle {
		fn server_says(&self, frame: &ServerFrame) {
			let _ = self
				.incoming_tx
				.send(Some(serde_json::to_string(frame).unwrap()));
		}

		fn close(&self) {
			let _ = self.incoming_tx.send(None);
		}

		fn set_silent(&self, silent: bool) {
			self.silent.store(silent, Ordering::SeqCst);
		}

		async fn next_sent(&self) -> ClientFrame {
			let text = self
				.sent_rx
				.lock()
				.await
				.recv()
				.await
				.expect("client frame sent");
			serde_json::from_str(&text).unwrap()
		}

		fn sent_frames(&self) -> Vec<ClientFrame> {
			self.sent_log.lock().unwrap().clone()
		}
	}

	struct FaultConn {
		sent_tx: tokio::sync::mpsc::UnboundedSender<String>,
		sent_log: Arc<Mutex<Vec<ClientFrame>>>,
		incoming_rx: Arc<tokio::sync::Mutex<tokio::sync::mpsc::UnboundedReceiver<Option<String>>>>,
		silent: Arc<AtomicBool>,
	}

	impl Connection for FaultConn {
		fn send(&self, text: String) -> BoxFuture<'static, Result<(), String>> {
			let sent_tx = self.sent_tx.clone();
			let sent_log = Arc::clone(&self.sent_log);
			Box::pin(async move {
				if let Ok(frame) = serde_json::from_str::<ClientFrame>(&text) {
					sent_log.lock().unwrap().push(frame);
				}
				let _ = sent_tx.send(text);
				Ok(())
			})
		}

		fn next(&self) -> BoxFuture<'static, Result<Option<String>, String>> {
			let incoming_rx = Arc::clone(&self.incoming_rx);
			let silent = Arc::clone(&self.silent);
			Box::pin(async move {
				let mut rx = incoming_rx.lock().await;
				while let Some(Some(text)) = rx.recv().await {
					if !silent.load(Ordering::SeqCst) {
						return Ok(Some(text));
					}
				}
				Ok(None)
			})
		}
	}

	impl FaultTransport {
		fn set_connect_delay(&self, delay: Duration) {
			self.state.lock().unwrap().connect_delay = delay;
		}

		fn fail_connects(&self, fail: bool) {
			self.state.lock().unwrap().fail_connects = fail;
		}

		fn connect_times(&self) -> Vec<tokio::time::Instant> {
			self.state.lock().unwrap().connects.clone()
		}

		fn connect_count(&self) -> usize {
			self.state.lock().unwrap().connects.len()
		}

		async fn wait_connection(&self, index: usize) -> FaultConnHandle {
			loop {
				let notify = {
					let state = self.state.lock().unwrap();
					if let Some(handle) = state.handles.get(index) {
						return handle.clone();
					}
					Arc::clone(&state.connect_notify)
				};
				notify.notified().await;
			}
		}
	}

	impl Transport for FaultTransport {
		fn connect(&self) -> BoxFuture<'static, Result<Box<dyn Connection>, String>> {
			let state = Arc::clone(&self.state);
			Box::pin(async move {
				let (delay, fail) = {
					let guard = state.lock().unwrap();
					(guard.connect_delay, guard.fail_connects)
				};
				if !delay.is_zero() {
					tokio::time::sleep(delay).await;
				}
				if fail {
					return Err("simulated offline".to_owned());
				}
				let (sent_tx, sent_rx) = tokio::sync::mpsc::unbounded_channel();
				let (incoming_tx, incoming_rx) = tokio::sync::mpsc::unbounded_channel();
				let sent_log = Arc::new(Mutex::new(Vec::new()));
				let silent = Arc::new(AtomicBool::new(false));
				let handle = FaultConnHandle {
					sent_rx: Arc::new(tokio::sync::Mutex::new(sent_rx)),
					sent_log: Arc::clone(&sent_log),
					incoming_tx,
					silent: Arc::clone(&silent),
				};
				let notify = {
					let mut guard = state.lock().unwrap();
					guard.connects.push(tokio::time::Instant::now());
					guard.handles.push(handle);
					Arc::clone(&guard.connect_notify)
				};
				notify.notify_waiters();
				Ok(Box::new(FaultConn {
					sent_tx,
					sent_log,
					incoming_rx: Arc::new(tokio::sync::Mutex::new(incoming_rx)),
					silent,
				}) as Box<dyn Connection>)
			})
		}
	}

	fn welcome(heartbeat_seconds: u64, epoch: Option<&str>) -> ServerFrame {
		ServerFrame::Welcome {
			connection: "conn-1".into(),
			version: 0,
			heartbeat_seconds,
			outdated_client: false,
			epoch: epoch.map(str::to_owned),
		}
	}

	#[test]
	fn jittered_backoff_respects_bounds_and_desynchronizes() {
		for attempt in 0_u32..=10 {
			let shift = attempt.saturating_add(1).min(20);
			let ceiling = BACKOFF_START
				.saturating_mul(1_u64 << shift)
				.min(BACKOFF_MAX);
			let floor = (ceiling / 2).max(BACKOFF_START.min(ceiling));
			let min = jittered_backoff_ms(attempt, 0);
			let max = jittered_backoff_ms(attempt, u64::MAX);
			assert_eq!(min, floor, "attempt {attempt}");
			assert!(max >= floor && max <= ceiling, "attempt {attempt}: {max}");

			let mut distinct = std::collections::HashSet::new();
			for seed in 0..32_u64 {
				let delay = jittered_backoff_ms(attempt, seed.wrapping_mul(37));
				assert!(delay >= floor && delay <= ceiling);
				distinct.insert(delay);
			}
			assert!(distinct.len() > 8, "attempt {attempt} should spread jitter");
		}
	}

	#[test]
	fn sse_frame_batch_encoder_respects_count_and_byte_limits() {
		let frames: Vec<String> = (0..5)
			.map(|id| serde_json::to_string(&ClientFrame::Unsub { id }).unwrap())
			.collect();
		let batches = encode_frame_batches(&frames, 2, 1024);
		assert_eq!(batches.len(), 3);
		for (index, body) in batches.iter().enumerate() {
			let parsed: Vec<ClientFrame> = serde_json::from_str(body).unwrap();
			let expected = if index < 2 { 2 } else { 1 };
			assert_eq!(parsed.len(), expected);
		}

		// Byte limit splits batches without dropping frames, and an oversized
		// single frame still emits its own one-element batch.
		let huge = serde_json::to_string(&ClientFrame::Auth {
			token: "x".repeat(200),
		})
		.unwrap();
		let small = serde_json::to_string(&ClientFrame::Ping).unwrap();
		let batches = encode_frame_batches(&[huge.clone(), small.clone(), small], 32, 64);
		assert_eq!(batches.len(), 2);
		let first: Vec<ClientFrame> = serde_json::from_str(&batches[0]).unwrap();
		let second: Vec<ClientFrame> = serde_json::from_str(&batches[1]).unwrap();
		assert!(matches!(first.as_slice(), [ClientFrame::Auth { .. }]));
		assert_eq!(second.len(), 2);
	}

	#[tokio::test(start_paused = true)]
	async fn flapping_connection_escalates_backoff_under_stability_guard() {
		start();
		tokio::task::LocalSet::new()
			.run_until(async {
				let transport = FaultTransport::default();
				let _client = LiveClient::new(&ClientConfig::new(), Arc::new(transport.clone()));

				// Repeatedly flap after 100ms (well below the 30s stability guard).
				for idx in 0..8 {
					let conn = transport.wait_connection(idx).await;
					let _ = conn.next_sent().await;
					conn.server_says(&welcome(60, None));
					tokio::time::sleep(Duration::from_millis(100)).await;
					conn.close();
				}

				let _stable_conn = transport.wait_connection(8).await;
				let times = transport.connect_times();
				assert_eq!(times.len(), 9);
				let first_gap = times[1].duration_since(times[0]);
				let late_gap = times[8].duration_since(times[7]);
				assert!(
					first_gap <= Duration::from_millis(700),
					"initial flap gap was {first_gap:?}"
				);
				assert!(
					late_gap >= Duration::from_secs(15),
					"flapping connection must escalate to capped backoff, got {late_gap:?}"
				);

				// Holding a connection healthy for >= 30s resets backoff back to
				// the initial `[250ms, 500ms]` window on the next drop.
				let stable = transport.wait_connection(8).await;
				let _ = stable.next_sent().await;
				stable.server_says(&welcome(60, None));
				tokio::time::sleep(Duration::from_millis(BACKOFF_RESET_AFTER_MS + 1_000)).await;
				let drop_at = tokio::time::Instant::now();
				stable.close();
				let _recovered = transport.wait_connection(9).await;
				let reset_gap = transport.connect_times()[9].duration_since(drop_at);
				assert!(
					reset_gap <= Duration::from_millis(600),
					"stable connection should reset backoff to initial window, got {reset_gap:?}"
				);
			})
			.await;
	}

	#[tokio::test(start_paused = true)]
	async fn server_reconnect_after_ms_is_honored_without_escalating_attempt() {
		start();
		tokio::task::LocalSet::new()
			.run_until(async {
				let transport = FaultTransport::default();
				let client = LiveClient::new(&ClientConfig::new(), Arc::new(transport.clone()));
				let mut statuses = client.watch_status();

				let conn0 = transport.wait_connection(0).await;
				let _ = conn0.next_sent().await;
				conn0.server_says(&welcome(30, Some("epoch-1")));
				let drain_at = tokio::time::Instant::now();
				conn0.server_says(&ServerFrame::Reconnect { after_ms: 2_500 });

				let mut saw_delay = false;
				while let Some(status) = statuses.next().await {
					if let LiveState::Reconnecting { attempt, next_in } = status.state {
						assert_eq!(attempt, 1);
						assert_eq!(next_in, Duration::from_millis(2_500));
						saw_delay = true;
						break;
					}
				}
				assert!(saw_delay);

				let _conn1 = transport.wait_connection(1).await;
				let elapsed = transport.connect_times()[1].duration_since(drain_at);
				assert!(
					elapsed >= Duration::from_millis(2_450)
						&& elapsed <= Duration::from_millis(2_600),
					"expected reconnect after ~2500ms, got {elapsed:?}"
				);
			})
			.await;
	}

	#[tokio::test(start_paused = true)]
	async fn idle_only_ping_sends_zero_pings_during_traffic_and_detects_silent_socket() {
		start();
		tokio::task::LocalSet::new()
			.run_until(async {
				let transport = FaultTransport::default();
				let _client = LiveClient::new(&ClientConfig::new(), Arc::new(transport.clone()));

				let conn0 = transport.wait_connection(0).await;
				assert!(matches!(conn0.next_sent().await, ClientFrame::Hello { .. }));
				conn0.server_says(&welcome(10, None));

				// Active traffic every 5s across 30s must generate zero client pings.
				for v in 1..=6_u64 {
					tokio::time::sleep(Duration::from_secs(5)).await;
					conn0.server_says(&transition(v));
				}
				tokio::task::yield_now().await;
				let pings = conn0
					.sent_frames()
					.into_iter()
					.filter(|frame| matches!(frame, ClientFrame::Ping))
					.count();
				assert_eq!(pings, 0, "idle-only ping must not fire while traffic flows");

				// Now go silent: at +10s the client sends Ping, and after
				// PING_TIMEOUT_MS (10s) without Pong it drops and reconnects.
				conn0.set_silent(true);
				let frame = conn0.next_sent().await;
				assert!(
					matches!(frame, ClientFrame::Ping),
					"expected idle ping, got {frame:?}"
				);

				let conn1 = transport.wait_connection(1).await;
				assert!(matches!(conn1.next_sent().await, ClientFrame::Hello { .. }));
			})
			.await;
	}

	#[tokio::test(start_paused = true)]
	async fn unanswered_mutation_proactively_probes_silent_socket() {
		start();
		tokio::task::LocalSet::new()
			.run_until(async {
				let transport = FaultTransport::default();
				let client = LiveClient::new(&ClientConfig::new(), Arc::new(transport.clone()));

				let conn0 = transport.wait_connection(0).await;
				assert!(matches!(conn0.next_sent().await, ClientFrame::Hello { .. }));
				conn0.server_says(&welcome(60, None));
				tokio::task::yield_now().await;

				// Socket becomes silent right as a mutation goes out.
				conn0.set_silent(true);
				let dispatched_at = tokio::time::Instant::now();
				let _answer = tokio::task::spawn_local(client.mutate(
					"save",
					json!({ "text": "hello" }),
					Some("k1".into()),
				));
				assert!(matches!(
					conn0.next_sent().await,
					ClientFrame::Mutate { .. }
				));

				// Within ~1s (well below the 60s idle heartbeat), the client
				// sends a proactive Ping probe.
				assert!(matches!(conn0.next_sent().await, ClientFrame::Ping));
				let probe_elapsed = dispatched_at.elapsed();
				assert!(
					probe_elapsed <= Duration::from_millis(1_500),
					"proactive probe took {probe_elapsed:?}"
				);

				// After ACTIVE_PROBE_TIMEOUT_MS (3s), the client reconnects and
				// replays the mutation.
				let conn1 = transport.wait_connection(1).await;
				assert!(matches!(conn1.next_sent().await, ClientFrame::Hello { .. }));
				assert!(matches!(
					conn1.next_sent().await,
					ClientFrame::Mutate { .. }
				));
				assert!(
					dispatched_at.elapsed() <= Duration::from_secs(6),
					"recovery took {:?}, should beat 60s heartbeat",
					dispatched_at.elapsed()
				);
			})
			.await;
	}

	#[tokio::test(start_paused = true)]
	async fn wake_replacement_race_recovers_silent_socket_and_keeps_healthy_socket() {
		start();
		tokio::task::LocalSet::new()
			.run_until(async {
				let transport = FaultTransport::default();
				let client = LiveClient::new(&ClientConfig::new(), Arc::new(transport.clone()));

				let conn0 = transport.wait_connection(0).await;
				assert!(matches!(conn0.next_sent().await, ClientFrame::Hello { .. }));
				conn0.server_says(&welcome(60, None));
				tokio::task::yield_now().await;

				// Healthy socket answers Pong within 50ms -> zero replacement dials.
				client.probe();
				assert!(matches!(conn0.next_sent().await, ClientFrame::Ping));
				tokio::time::sleep(Duration::from_millis(50)).await;
				conn0.server_says(&ServerFrame::Pong);
				tokio::time::sleep(Duration::from_millis(500)).await;
				assert_eq!(transport.connect_count(), 1);

				// Silent socket ignores Ping -> replacement socket dials after
				// 150ms and takes over in well under 1.5s virtual time.
				conn0.set_silent(true);
				transport.set_connect_delay(Duration::from_millis(50));
				let probe_at = tokio::time::Instant::now();
				client.probe();
				assert!(matches!(conn0.next_sent().await, ClientFrame::Ping));

				let conn1 = transport.wait_connection(1).await;
				assert!(matches!(conn1.next_sent().await, ClientFrame::Hello { .. }));
				let recovered_in = probe_at.elapsed();
				assert!(
					recovered_in <= Duration::from_millis(1_500),
					"wake replacement took {recovered_in:?}"
				);
			})
			.await;
	}

	#[tokio::test]
	async fn shared_subscription_deduplicates_patches_shadow_and_forwards_initial_error() {
		start();
		tokio::task::LocalSet::new()
			.run_until(async {
				let transport = FaultTransport::default();
				let client = LiveClient::new(&ClientConfig::new(), Arc::new(transport.clone()));

				let conn = transport.wait_connection(0).await;
				assert!(matches!(conn.next_sent().await, ClientFrame::Hello { .. }));

				let (guard_a, mut rx_a) = client.subscribe_shared("notes", json!({ "room": 1 }));
				let (guard_b, mut rx_b) = client.subscribe_shared("notes", json!({ "room": 1 }));
				let ClientFrame::Sub { id, query, .. } = conn.next_sent().await else {
					panic!("expected one Sub frame");
				};
				assert_eq!(query, "notes");
				tokio::task::yield_now().await;
				let sub_count = conn
					.sent_frames()
					.into_iter()
					.filter(|frame| matches!(frame, ClientFrame::Sub { .. }))
					.count();
				assert_eq!(sub_count, 1, "two callers must share one server Sub");

				conn.server_says(&ServerFrame::Done {
					request: id,
					ok: Some(json!([{ "id": "a", "body": "one" }])),
					err: None,
					version: 1,
				});
				let expected_v1 = SharedUpdate::Value(Arc::new(SharedValue::new(Arc::new(
					json!([{ "id": "a", "body": "one" }]),
				))));
				assert_eq!(rx_a.next().await, Some(expected_v1.clone()));
				assert_eq!(rx_b.next().await, Some(expected_v1));

				// Patch updates shadow JSON in place and fans out to both listeners.
				conn.server_says(&ServerFrame::Transition(Transition {
					from: 1,
					to: 2,
					full: false,
					updates: vec![crate::live::SubscriptionUpdate {
						id,
						update: Update::Patch(crate::live::Patch {
							remove: vec![],
							upsert: vec![crate::live::Upsert {
								at: 0,
								value: json!({ "id": "a", "body": "two" }),
							}],
							..crate::live::Patch::default()
						}),
					}],
				}));
				let expected_v2 = SharedUpdate::Value(Arc::new(SharedValue::new(Arc::new(
					json!([{ "id": "a", "body": "two" }]),
				))));
				assert_eq!(rx_a.next().await, Some(expected_v2.clone()));
				assert_eq!(rx_b.next().await, Some(expected_v2.clone()));

				// Late joiner immediately receives the patched shadow without sending another Sub.
				let (guard_c, mut rx_c) = client.subscribe_shared("notes", json!({ "room": 1 }));
				assert_eq!(rx_c.next().await, Some(expected_v2));

				drop(guard_a);
				drop(guard_b);
				tokio::task::yield_now().await;
				assert!(
					!conn
						.sent_frames()
						.iter()
						.any(|frame| matches!(frame, ClientFrame::Unsub { .. })),
					"unsub must wait until last listener leaves"
				);

				drop(guard_c);
				assert!(matches!(
					conn.next_sent().await,
					ClientFrame::Unsub { id: unsub_id } if unsub_id == id
				));

				// Initial subscription errors in Done are forwarded rather than dropped.
				let (_err_guard, mut err_rx) = client.subscribe_shared("secret", json!({}));
				let ClientFrame::Sub { id: err_id, .. } = conn.next_sent().await else {
					panic!("expected Sub for secret");
				};
				conn.server_says(&ServerFrame::Done {
					request: err_id,
					ok: None,
					err: Some(WireError {
						status: 403,
						message: "forbidden".into(),
						code: Some("forbidden".into()),
						retry_after: None,
					}),
					version: 2,
				});
				assert!(matches!(
					err_rx.next().await,
					Some(SharedUpdate::Err(WireError { status: 403, .. }))
				));
			})
			.await;
	}

	#[tokio::test]
	async fn welcome_epoch_is_stored_and_echoed_on_resume() {
		start();
		tokio::task::LocalSet::new()
			.run_until(async {
				let transport = FaultTransport::default();
				let client = LiveClient::new(&ClientConfig::new(), Arc::new(transport.clone()));

				let conn0 = transport.wait_connection(0).await;
				assert!(
					matches!(conn0.next_sent().await, ClientFrame::Hello { resume: None }),
					"fresh Hello must omit redundant empty resume"
				);

				conn0.server_says(&welcome(30, Some("epoch-42")));
				let (id, mut updates) = client.subscribe("notes", json!({}));
				assert!(matches!(conn0.next_sent().await, ClientFrame::Sub { .. }));
				conn0.server_says(&ServerFrame::Done {
					request: id,
					ok: Some(json!([])),
					err: None,
					version: 1,
				});
				let _ = updates.next().await;
				assert_eq!(client.epoch().as_deref(), Some("epoch-42"));

				conn0.close();
				let conn1 = transport.wait_connection(1).await;
				let ClientFrame::Hello {
					resume: Some(second_resume),
				} = conn1.next_sent().await
				else {
					panic!("expected resume Hello");
				};
				assert_eq!(second_resume.epoch.as_deref(), Some("epoch-42"));
			})
			.await;
	}

	#[test]
	fn bdp_adaptive_stream_window_grows_with_rtt_and_shrinks_under_backpressure() {
		let rtt = Arc::new(AtomicU64::new(0));
		// Small explicit window (< 16) stays exact and non-adaptive.
		let fixed = StreamCounts::new(4, Arc::clone(&rtt));
		fixed.buffered.store(4, Ordering::Relaxed);
		assert_eq!(fixed.on_item_taken(), 0);
		assert_eq!(fixed.on_item_taken(), 2);
		assert_eq!(fixed.window.load(Ordering::Relaxed), 4);

		// Adaptive window (>= 16) grows with RTT when consumer drains fast.
		rtt.store(200, Ordering::Relaxed);
		let counts = StreamCounts::new(64, Arc::clone(&rtt));
		counts.buffered.store(32, Ordering::Relaxed);
		let mut grant = 0;
		for _ in 0..32 {
			grant = counts.on_item_taken();
		}
		assert!(
			grant > 32,
			"expected credit grant to grow window, got {grant}"
		);
		let grown = counts.window.load(Ordering::Relaxed);
		assert_eq!(grown, 128, "smooth 2x growth per window cycle");

		// Heavy backpressure (buffered >= 75% of window) shrinks window back down.
		counts.buffered.store(grown + 64, Ordering::Relaxed);
		let mut shrunk_grant = 0;
		for _ in 0..64 {
			shrunk_grant = counts.on_item_taken();
		}
		assert!(
			counts.window.load(Ordering::Relaxed) < grown,
			"expected window to shrink under backpressure"
		);
		assert!(shrunk_grant < 64);
	}

	#[tokio::test(start_paused = true)]
	async fn chunked_frames_reset_liveness_timer_on_each_arriving_part() {
		start();
		tokio::task::LocalSet::new()
			.run_until(async {
				let transport = FaultTransport::default();
				let client = LiveClient::new(&ClientConfig::new(), Arc::new(transport.clone()));

				let conn0 = transport.wait_connection(0).await;
				let _ = conn0.next_sent().await; // Hello
				// Short 10s heartbeat so we can verify intermediate chunks keep the socket alive.
				conn0.server_says(&welcome(10, None));
				let (id, mut updates) = client.subscribe("big_doc", json!({}));
				assert!(matches!(conn0.next_sent().await, ClientFrame::Sub { .. }));

				// Split a Done frame into 4 text chunks delivered 6s apart (total 18s > 10s heartbeat + 10s ping timeout if silent!).
				let payload = serde_json::to_string(&ServerFrame::Done {
					request: id,
					ok: Some(json!({ "text": "a".repeat(200) })),
					err: None,
					version: 1,
				})
				.unwrap();
				let chunks = crate::live::chunk_text_frame(1, &payload, 64);
				assert!(chunks.len() >= 3);

				for (idx, chunk) in chunks.iter().enumerate() {
					tokio::time::advance(Duration::from_secs(6)).await;
					tokio::task::yield_now().await;
					let _ = conn0.incoming_tx.send(Some(chunk.clone()));
					tokio::task::yield_now().await;
					if idx + 1 < chunks.len() {
						assert_eq!(
							transport.connect_count(),
							1,
							"intermediate chunk {idx} must refresh liveness without dropping connection"
						);
					}
				}

				let first = tokio::time::timeout(Duration::from_secs(1), updates.next())
					.await
					.expect("reassembled chunked Done arrives")
					.expect("subscription yields value");
				assert!(matches!(first, Update::Ok(_)));
				assert_eq!(transport.connect_count(), 1);
			})
			.await;
	}

	#[derive(Clone, Default)]
	struct FailingRefresh;

	impl Credentials for FailingRefresh {
		fn authorization(&self) -> BoxFuture<'_, Result<Option<String>, FnError>> {
			Box::pin(std::future::ready(Ok(Some("Bearer expired".to_owned()))))
		}

		fn refused(&self, _sent: Option<String>) -> BoxFuture<'_, Result<bool, FnError>> {
			Box::pin(std::future::ready(Ok(false)))
		}
	}

	#[test]
	fn header_stamp_is_deterministic_fnv1a() {
		let stamp = header_stamp("Bearer test-token-123");
		assert_eq!(stamp.len(), 16);
		assert_eq!(stamp, header_stamp("Bearer test-token-123"));
		assert_ne!(stamp, header_stamp("Bearer test-token-456"));
		assert!(!stamp.contains("Bearer"));
		// Exact 64-bit FNV-1a of empty string is the offset basis.
		assert_eq!(header_stamp(""), "cbf29ce484222325");
	}

	#[tokio::test(start_paused = true)]
	async fn refused_credentials_preserve_and_replay_offline_queue_when_renewed() {
		start();
		tokio::task::LocalSet::new()
			.run_until(async {
				let transport = FaultTransport::default();
				let queue = crate::client::MemoryQueue::new();
				let credentials = Refreshing::default();
				let client = LiveClient::new(
					&ClientConfig::new()
						.credentials(credentials)
						.offline_store(queue.clone()),
					Arc::new(transport.clone()),
				);

				let conn0 = transport.wait_connection(0).await;
				assert!(matches!(
					conn0.next_sent().await,
					ClientFrame::Auth { token } if token == "old"
				));
				assert!(matches!(conn0.next_sent().await, ClientFrame::Hello { .. }));

				let answer = tokio::task::spawn_local(client.mutate(
					"post_message",
					json!({ "body": "offline-draft" }),
					Some("k-renew".to_owned()),
				));
				assert!(matches!(
					conn0.next_sent().await,
					ClientFrame::Mutate { name, .. } if name == "post_message"
				));

				// Server refuses the expired token and immediately closes the
				// socket, matching `session.rs::refuse_identity`.
				conn0.server_says(&ServerFrame::AuthStatus {
					refused: true,
					expiring: false,
				});
				conn0.close();

				// Advance past the initial reconnect backoff so the refreshed
				// connection opens.
				tokio::time::advance(Duration::from_millis(600)).await;
				let conn1 = transport.wait_connection(1).await;
				assert!(matches!(
					conn1.next_sent().await,
					ClientFrame::Auth { token } if token == "new"
				));
				assert!(matches!(conn1.next_sent().await, ClientFrame::Hello { .. }));
				let ClientFrame::Mutate {
					request, name, key, ..
				} = conn1.next_sent().await
				else {
					panic!("expected queued mutation to replay under renewed token");
				};
				assert_eq!(name, "post_message");
				assert_eq!(key.as_deref(), Some("k-renew"));

				// Persisted queue kept the mutation restamped to the new token.
				assert_eq!(queue.calls().len(), 1);
				assert_eq!(
					queue.calls()[0].as_identity.as_deref(),
					Some(header_stamp("Bearer new").as_str())
				);
				assert!(queue.calls()[0].attempted);

				conn1.server_says(&ServerFrame::Done {
					request,
					ok: Some(json!({ "saved": true })),
					err: None,
					version: 0,
				});
				let outcome = tokio::time::timeout(Duration::from_secs(2), answer)
					.await
					.expect("renewed mutation resolves")
					.unwrap()
					.expect("renewed mutation succeeds");
				assert_eq!(outcome, json!({ "saved": true }));
				assert_eq!(client.status().queued, 0);
			})
			.await;
	}

	#[tokio::test]
	async fn refused_credentials_drop_offline_queue_when_renewal_fails() {
		start();
		tokio::task::LocalSet::new()
			.run_until(async {
				let socket = Memory::default();
				let queue = crate::client::MemoryQueue::new();
				let client = LiveClient::new(
					&ClientConfig::new()
						.credentials(FailingRefresh)
						.offline_store(queue.clone()),
					Arc::new(socket.clone()),
				);

				let _ = socket.next_sent().await; // Auth
				let _ = socket.next_sent().await; // Hello

				let answer = tokio::task::spawn_local(client.mutate(
					"post_message",
					json!({ "body": "denied" }),
					Some("k-denied".to_owned()),
				));
				assert!(matches!(
					socket.next_sent().await,
					ClientFrame::Mutate { .. }
				));

				socket.server_says(&ServerFrame::AuthStatus {
					refused: true,
					expiring: false,
				});

				let error = tokio::time::timeout(Duration::from_secs(2), answer)
					.await
					.expect("failed renewal resolves caller")
					.unwrap()
					.unwrap_err();
				assert!(
					matches!(&error, FnError::Server(message) if message.contains("sign in again")),
					"{error:?}"
				);
				assert_eq!(client.status().queued, 0);
			})
			.await;
	}

	#[tokio::test(start_paused = true)]
	async fn offline_precondition_skips_stale_mutation_and_replays_fresh_one() {
		start();
		tokio::task::LocalSet::new()
			.run_until(async {
				let transport = FaultTransport::default();
				transport.fail_connects(true);
				let queue = crate::client::MemoryQueue::new();
				let client = LiveClient::new(
					&ClientConfig::new().offline_store(queue.clone()),
					Arc::new(transport.clone()),
				);
				client.set_offline_precondition(|call: &QueuedCall| {
					call.seen_state.as_deref() != Some("rev-stale")
				});

				let stale = tokio::task::spawn_local(client.mutate_with_seen_state(
					"edit_doc",
					json!({ "title": "old" }),
					Some("k-stale".to_owned()),
					Some("rev-stale".to_owned()),
				));
				let fresh = tokio::task::spawn_local(client.mutate_with_seen_state(
					"edit_doc",
					json!({ "title": "new" }),
					Some("k-fresh".to_owned()),
					Some("rev-current".to_owned()),
				));

				// Bring the connection up and flush immediately.
				transport.fail_connects(false);
				client.flush_offline_queue();

				let conn0 = transport.wait_connection(0).await;
				assert!(matches!(conn0.next_sent().await, ClientFrame::Hello { .. }));

				// Only the fresh mutation should be transmitted.
				let ClientFrame::Mutate {
					request, args, key, ..
				} = conn0.next_sent().await
				else {
					panic!("expected only the fresh mutation");
				};
				assert_eq!(args, json!({ "title": "new" }));
				assert_eq!(key.as_deref(), Some("k-fresh"));

				// The stale mutation fails with 409 offline_precondition_failed.
				let stale_err = tokio::time::timeout(Duration::from_secs(2), stale)
					.await
					.expect("stale mutation settles")
					.unwrap()
					.unwrap_err();
				assert!(
					matches!(
						&stale_err,
						FnError::Refused { status: 409, code, .. }
							if code == "offline_precondition_failed"
					),
					"{stale_err:?}"
				);

				conn0.server_says(&ServerFrame::Done {
					request,
					ok: Some(json!({ "ok": true })),
					err: None,
					version: 0,
				});
				let fresh_ok = tokio::time::timeout(Duration::from_secs(2), fresh)
					.await
					.expect("fresh mutation settles")
					.unwrap()
					.expect("fresh mutation succeeds");
				assert_eq!(fresh_ok, json!({ "ok": true }));
			})
			.await;
	}

	#[tokio::test]
	async fn offline_queue_evicts_oldest_call_when_over_call_limit() {
		start();
		tokio::task::LocalSet::new()
			.run_until(async {
				let transport = FaultTransport::default();
				transport.fail_connects(true);
				let queue = crate::client::MemoryQueue::new();
				let client = LiveClient::new(
					&ClientConfig::new().offline_store(queue),
					Arc::new(transport),
				);

				let first = tokio::task::spawn_local(client.mutate(
					"write_item",
					json!({ "i": 0 }),
					Some("k-0".to_owned()),
				));
				for index in 1..=MAX_OFFLINE_QUEUE_CALLS {
					let _pending = client.mutate(
						"write_item",
						json!({ "i": index }),
						Some(format!("k-{index}")),
					);
				}

				assert_eq!(client.status().queued, MAX_OFFLINE_QUEUE_CALLS);
				let evicted_err = tokio::time::timeout(Duration::from_secs(2), first)
					.await
					.expect("evicted oldest caller settles immediately")
					.unwrap()
					.unwrap_err();
				assert!(
					matches!(
						&evicted_err,
						FnError::Refused { status: 507, code, .. } if code == "offline_queue_full"
					),
					"{evicted_err:?}"
				);
			})
			.await;
	}

	#[derive(Clone, Default)]
	struct ScriptedPreflight {
		rules: Arc<Mutex<HashMap<String, PreflightRule>>>,
	}

	#[derive(Clone)]
	enum PreflightRule {
		Ok {
			delay: Duration,
			env_id: Option<String>,
		},
		Err(String),
		Blackhole,
	}

	impl ScriptedPreflight {
		fn set(&self, route_id: &str, rule: PreflightRule) {
			self.rules.lock().unwrap().insert(route_id.to_owned(), rule);
		}
	}

	impl super::super::routes::RoutePreflight for ScriptedPreflight {
		fn check(
			&self,
			endpoint: &super::super::routes::RouteEndpoint,
		) -> BoxFuture<'static, Result<super::super::routes::PreflightResult, String>> {
			let rule = self
				.rules
				.lock()
				.unwrap()
				.get(&endpoint.id)
				.cloned()
				.unwrap_or(PreflightRule::Ok {
					delay: Duration::ZERO,
					env_id: endpoint.expected_env_id.clone(),
				});
			Box::pin(async move {
				match rule {
					PreflightRule::Ok { delay, env_id } => {
						if !delay.is_zero() {
							tokio::time::sleep(delay).await;
						}
						Ok(super::super::routes::PreflightResult { env_id })
					}
					PreflightRule::Err(message) => Err(message),
					PreflightRule::Blackhole => std::future::pending().await,
				}
			})
		}
	}

	fn make_route_dialer(routes: Vec<(&str, FaultTransport)>) -> super::super::routes::RouteDialFn {
		let map: HashMap<String, FaultTransport> = routes
			.into_iter()
			.map(|(id, transport)| (id.to_owned(), transport))
			.collect();
		let map = Arc::new(map);
		Arc::new(move |endpoint| {
			let route_id = endpoint.id.clone();
			let transport = map.get(&route_id).cloned();
			Box::pin(async move {
				let Some(transport) = transport else {
					return Err(format!("missing transport for {route_id}"));
				};
				transport.connect().await
			})
		})
	}

	#[tokio::test(start_paused = true)]
	async fn multi_route_failover_completes_under_4s_when_lan_blackholes() {
		start();
		tokio::task::LocalSet::new()
			.run_until(async {
				let lan_tx = FaultTransport::default();
				let public_tx = FaultTransport::default();
				let preflight = ScriptedPreflight::default();
				preflight.set("lan", PreflightRule::Blackhole);
				preflight.set(
					"public",
					PreflightRule::Ok {
						delay: Duration::from_millis(100),
						env_id: Some("env-prod".to_owned()),
					},
				);

				let endpoints = vec![
					super::super::routes::RouteEndpoint::new(
						"lan",
						"https://macbook.local:4242",
						super::super::routes::RouteKind::Lan,
					)
					.expected_env_id("env-prod"),
					super::super::routes::RouteEndpoint::new(
						"public",
						"https://api.example.com",
						super::super::routes::RouteKind::Public,
					)
					.expected_env_id("env-prod"),
				];
				let multi = super::super::routes::MultiRouteTransport::new(
					endpoints,
					super::super::routes::RoutePolicy::default(),
					Arc::new(preflight),
					make_route_dialer(vec![("lan", lan_tx.clone()), ("public", public_tx.clone())]),
				);

				let started = tokio::time::Instant::now();
				let client = LiveClient::new(&ClientConfig::new(), Arc::new(multi.clone()));

				// Yield once so the spawned `run()` task starts its preflight at t = 0,
				// then let the paused clock auto-advance past the 2.5s timeout.
				tokio::task::yield_now().await;
				let conn = public_tx.wait_connection(0).await;
				assert!(matches!(conn.next_sent().await, ClientFrame::Hello { .. }));
				let elapsed = started.elapsed();

				assert!(
					elapsed <= Duration::from_millis(4_000),
					"multi-route failover took {elapsed:?}, expected <= 4000ms"
				);
				assert_eq!(lan_tx.connect_count(), 0);
				assert_eq!(multi.metrics().active_route_id.as_deref(), Some("public"));
				assert_eq!(
					multi.metrics().last_working_route_id.as_deref(),
					Some("public")
				);
				assert!(client.status().is_live());
			})
			.await;
	}

	#[tokio::test(start_paused = true)]
	async fn make_before_break_upgrade_defers_while_action_in_flight_and_cuts_over_on_done() {
		start();
		tokio::task::LocalSet::new()
			.run_until(async {
				let lan_tx = FaultTransport::default();
				let public_tx = FaultTransport::default();
				let preflight = ScriptedPreflight::default();
				preflight.set("lan", PreflightRule::Err("lan unreachable".to_owned()));
				preflight.set(
					"public",
					PreflightRule::Ok {
						delay: Duration::ZERO,
						env_id: None,
					},
				);

				let endpoints = vec![
					super::super::routes::RouteEndpoint::new(
						"lan",
						"https://macbook.local:4242",
						super::super::routes::RouteKind::Lan,
					),
					super::super::routes::RouteEndpoint::new(
						"public",
						"https://api.example.com",
						super::super::routes::RouteKind::Public,
					),
				];
				let multi = super::super::routes::MultiRouteTransport::new(
					endpoints,
					super::super::routes::RoutePolicy::default(),
					Arc::new(preflight.clone()),
					make_route_dialer(vec![("lan", lan_tx.clone()), ("public", public_tx.clone())]),
				);

				let client = LiveClient::new(&ClientConfig::new(), Arc::new(multi.clone()));
				let pub_conn = public_tx.wait_connection(0).await;
				assert!(matches!(
					pub_conn.next_sent().await,
					ClientFrame::Hello { .. }
				));
				pub_conn.server_says(&welcome(30, None));
				assert_eq!(multi.metrics().active_route_id.as_deref(), Some("public"));

				// Start an at-most-once action on the Public fallback route.
				let action =
					tokio::task::spawn_local(client.act("charge", json!({ "cents": 500 })));
				let ClientFrame::Act { request, .. } = pub_conn.next_sent().await else {
					panic!("expected Act frame on Public route");
				};

				// LAN comes back online; trigger upgrade probe via network change.
				preflight.set(
					"lan",
					PreflightRule::Ok {
						delay: Duration::from_millis(20),
						env_id: None,
					},
				);
				client.notify_network_change();
				// Send normal Pong traffic on Public to prove inbound frames never
				// cancel the make-before-break upgrade probe.
				pub_conn.server_says(&ServerFrame::Pong);

				tokio::time::advance(Duration::from_millis(50)).await;
				let lan_conn = lan_tx.wait_connection(0).await;
				tokio::task::yield_now().await;

				// Because the action is still in flight, cutover MUST be deferred:
				// active route stays "public" and no Hello went out on LAN yet.
				assert_eq!(
					multi.metrics().active_route_id.as_deref(),
					Some("public"),
					"cutover must wait until in-flight action finishes"
				);
				assert_eq!(multi.metrics().upgrades, 0);

				// Action finishes on Public -> resolves Ok AND cuts over cleanly to LAN.
				pub_conn.server_says(&ServerFrame::Done {
					request,
					ok: Some(json!({ "charged": true })),
					err: None,
					version: 0,
				});

				let action_result = tokio::time::timeout(Duration::from_secs(2), action)
					.await
					.expect("in-flight action completes")
					.unwrap()
					.expect("in-flight action succeeds without drop");
				assert_eq!(action_result, json!({ "charged": true }));

				assert!(matches!(
					lan_conn.next_sent().await,
					ClientFrame::Hello { .. }
				));
				assert_eq!(multi.metrics().active_route_id.as_deref(), Some("lan"));
				assert_eq!(multi.metrics().upgrades, 1);
			})
			.await;
	}

	#[tokio::test(start_paused = true)]
	async fn flapping_lan_route_drops_at_most_twice_in_ten_virtual_minutes() {
		start();
		tokio::task::LocalSet::new()
			.run_until(async {
				let lan_tx = FaultTransport::default();
				let public_tx = FaultTransport::default();
				let preflight = ScriptedPreflight::default();
				let endpoints = vec![
					super::super::routes::RouteEndpoint::new(
						"lan",
						"https://macbook.local:4242",
						super::super::routes::RouteKind::Lan,
					),
					super::super::routes::RouteEndpoint::new(
						"public",
						"https://api.example.com",
						super::super::routes::RouteKind::Public,
					),
				];
				let multi = super::super::routes::MultiRouteTransport::new(
					endpoints,
					super::super::routes::RoutePolicy::default(),
					Arc::new(preflight),
					make_route_dialer(vec![("lan", lan_tx.clone()), ("public", public_tx.clone())]),
				);

				let _client = LiveClient::new(&ClientConfig::new(), Arc::new(multi.clone()));
				let mut lan_drops = 0_usize;
				let mut seen_lan_conns = 0_usize;

				// Simulate 10 virtual minutes in 1-second steps; every time LAN
				// opens, drop it 5s later while Public stays completely stable.
				let mut drop_due: Option<(usize, usize)> = None;
				for sec in 0..600_usize {
					tokio::task::yield_now().await;
					let cur_lan = lan_tx.connect_count();
					if cur_lan > seen_lan_conns {
						let idx = seen_lan_conns;
						seen_lan_conns = cur_lan;
						drop_due = Some((idx, sec + 5));
					}
					if let Some((idx, due)) = drop_due
						&& sec >= due
					{
						let handle = lan_tx.wait_connection(idx).await;
						handle.close();
						lan_drops += 1;
						drop_due = None;
					}
					tokio::time::advance(Duration::from_secs(1)).await;
				}

				assert!(
					lan_drops <= 2,
					"anti-flap cooldown should cap drops to <= 2 in 10m, got {lan_drops}"
				);
				assert!(
					public_tx.connect_count() >= 1,
					"should fail over onto Public fallback"
				);
			})
			.await;
	}

	async fn reply_pending_pings(conn: &FaultConnHandle) {
		let mut rx = conn.sent_rx.lock().await;
		while let Ok(text) = rx.try_recv() {
			if matches!(serde_json::from_str(&text), Ok(ClientFrame::Ping)) {
				conn.server_says(&ServerFrame::Pong);
			}
		}
	}

	#[tokio::test(start_paused = true)]
	async fn idle_connection_triggers_zero_reconnects_in_five_virtual_minutes() {
		start();
		tokio::task::LocalSet::new()
			.run_until(async {
				let transport = FaultTransport::default();
				let _client = LiveClient::new(&ClientConfig::new(), Arc::new(transport.clone()));
				let conn = transport.wait_connection(0).await;
				assert!(matches!(conn.next_sent().await, ClientFrame::Hello { .. }));
				conn.server_says(&welcome(30, None));

				// Reply to every idle ping with Pong over 5 virtual minutes (300s).
				for _ in 0..300 {
					tokio::time::advance(Duration::from_secs(1)).await;
					tokio::task::yield_now().await;
					reply_pending_pings(&conn).await;
				}

				assert_eq!(
					transport.connect_count(),
					1,
					"idle connection must perform 0 reconnects over 5 virtual minutes"
				);
			})
			.await;
	}

	#[tokio::test(start_paused = true)]
	async fn preflight_rejects_wrong_env_id_and_tls_downgrade_before_credentials() {
		start();
		tokio::task::LocalSet::new()
			.run_until(async {
				let wrong_env_tx = FaultTransport::default();
				let http_downgrade_tx = FaultTransport::default();
				let relay_tx = FaultTransport::default();
				let preflight = ScriptedPreflight::default();
				preflight.set(
					"lan",
					PreflightRule::Ok {
						delay: Duration::ZERO,
						env_id: Some("wrong-staging-env".to_owned()),
					},
				);
				preflight.set(
					"insecure",
					PreflightRule::Ok {
						delay: Duration::ZERO,
						env_id: Some("env-prod".to_owned()),
					},
				);
				preflight.set(
					"relay",
					PreflightRule::Ok {
						delay: Duration::ZERO,
						env_id: Some("env-prod".to_owned()),
					},
				);

				let endpoints = vec![
					super::super::routes::RouteEndpoint::new(
						"lan",
						"https://lan.local:4242",
						super::super::routes::RouteKind::Lan,
					)
					.expected_env_id("env-prod"),
					super::super::routes::RouteEndpoint::new(
						"insecure",
						"http://plain.example.com",
						super::super::routes::RouteKind::Public,
					)
					.expected_env_id("env-prod"),
					super::super::routes::RouteEndpoint::new(
						"relay",
						"https://relay.example.com",
						super::super::routes::RouteKind::Relay,
					)
					.expected_env_id("env-prod"),
				];
				let multi = super::super::routes::MultiRouteTransport::new(
					endpoints,
					super::super::routes::RoutePolicy::default(),
					Arc::new(preflight),
					make_route_dialer(vec![
						("lan", wrong_env_tx.clone()),
						("insecure", http_downgrade_tx.clone()),
						("relay", relay_tx.clone()),
					]),
				);

				let _client = LiveClient::new(
					&ClientConfig::new().credentials(Refreshing::default()),
					Arc::new(multi.clone()),
				);

				let conn = relay_tx.wait_connection(0).await;
				assert!(matches!(conn.next_sent().await, ClientFrame::Auth { .. }));
				assert_eq!(
					wrong_env_tx.connect_count(),
					0,
					"mismatched env_id route must never be dialed or receive credentials"
				);
				assert_eq!(
					http_downgrade_tx.connect_count(),
					0,
					"http:// downgrade route must never be dialed when https:// exists"
				);
				assert_eq!(multi.metrics().active_route_id.as_deref(), Some("relay"));
			})
			.await;
	}

	#[tokio::test(start_paused = true)]
	async fn dead_socket_wake_via_notify_network_change_recovers_under_1500ms() {
		start();
		tokio::task::LocalSet::new()
			.run_until(async {
				let transport = FaultTransport::default();
				let client = LiveClient::new(&ClientConfig::new(), Arc::new(transport.clone()));
				let conn0 = transport.wait_connection(0).await;
				assert!(matches!(conn0.next_sent().await, ClientFrame::Hello { .. }));
				conn0.server_says(&welcome(30, None));

				// Socket becomes silently blackholed; egress IP changes.
				conn0.set_silent(true);
				let started = tokio::time::Instant::now();
				client.notify_network_change();
				tokio::time::advance(Duration::from_millis(200)).await;
				let conn1 = transport.wait_connection(1).await;
				assert!(matches!(conn1.next_sent().await, ClientFrame::Hello { .. }));
				let elapsed = started.elapsed();
				assert!(
					elapsed <= Duration::from_millis(1_500),
					"dead-socket wake recovery took {elapsed:?}, expected <= 1500ms"
				);
			})
			.await;
	}

	#[tokio::test(start_paused = true)]
	async fn initial_preferred_route_is_tried_first_on_cold_start() {
		start();
		tokio::task::LocalSet::new()
			.run_until(async {
				let lan_tx = FaultTransport::default();
				let tailnet_tx = FaultTransport::default();
				let preflight = ScriptedPreflight::default();
				let endpoints = vec![
					super::super::routes::RouteEndpoint::new(
						"lan",
						"https://lan.local",
						super::super::routes::RouteKind::Lan,
					),
					super::super::routes::RouteEndpoint::new(
						"tailnet",
						"https://node.tail.ts.net",
						super::super::routes::RouteKind::Tailnet,
					),
				];
				let multi = super::super::routes::MultiRouteTransport::new(
					endpoints,
					super::super::routes::RoutePolicy::default(),
					Arc::new(preflight),
					make_route_dialer(vec![
						("lan", lan_tx.clone()),
						("tailnet", tailnet_tx.clone()),
					]),
				)
				.with_initial_preferred(Some("tailnet".to_owned()));

				let _client = LiveClient::new(&ClientConfig::new(), Arc::new(multi.clone()));
				let conn = tailnet_tx.wait_connection(0).await;
				assert!(matches!(conn.next_sent().await, ClientFrame::Hello { .. }));
				assert_eq!(multi.metrics().active_route_id.as_deref(), Some("tailnet"));
				assert_eq!(lan_tx.connect_count(), 0);
			})
			.await;
	}

	#[derive(Clone, Default)]
	struct WireFaultTransport {
		state: Arc<Mutex<WireFaultState>>,
	}

	#[derive(Default)]
	struct WireFaultState {
		handles: Vec<WireConnHandle>,
		connect_notify: Arc<Notify>,
	}

	#[derive(Clone)]
	struct WireConnHandle {
		sent_rx: Arc<tokio::sync::Mutex<tokio::sync::mpsc::UnboundedReceiver<Vec<u8>>>>,
		incoming_tx: tokio::sync::mpsc::UnboundedSender<Option<Vec<u8>>>,
	}

	impl WireConnHandle {
		async fn next_binary(&self) -> Vec<u8> {
			self.sent_rx
				.lock()
				.await
				.recv()
				.await
				.expect("client wire binary frame")
		}

		fn send_binary(&self, bytes: Vec<u8>) {
			let _ = self.incoming_tx.send(Some(bytes));
		}

		fn close(&self) {
			let _ = self.incoming_tx.send(None);
		}
	}

	struct WireFaultConn {
		sent_tx: tokio::sync::mpsc::UnboundedSender<Vec<u8>>,
		incoming_rx: Arc<tokio::sync::Mutex<tokio::sync::mpsc::UnboundedReceiver<Option<Vec<u8>>>>>,
	}

	impl Connection for WireFaultConn {
		fn is_wire(&self) -> bool {
			true
		}

		fn send(&self, _text: String) -> BoxFuture<'static, Result<(), String>> {
			Box::pin(std::future::ready(Err(
				"wire test connection expects binary frames".to_owned(),
			)))
		}

		fn send_binary(&self, bytes: Vec<u8>) -> BoxFuture<'static, Result<(), String>> {
			let sent_tx = self.sent_tx.clone();
			Box::pin(async move {
				let _ = sent_tx.send(bytes);
				Ok(())
			})
		}

		fn next(&self) -> BoxFuture<'static, Result<Option<String>, String>> {
			Box::pin(std::future::ready(Ok(None)))
		}

		fn next_message(&self) -> BoxFuture<'static, Result<Option<WireMessage>, String>> {
			let incoming_rx = Arc::clone(&self.incoming_rx);
			Box::pin(async move {
				let mut rx = incoming_rx.lock().await;
				Ok(rx.recv().await.flatten().map(WireMessage::Binary))
			})
		}
	}

	impl WireFaultTransport {
		async fn wait_connection(&self, index: usize) -> WireConnHandle {
			loop {
				let notify = {
					let state = self.state.lock().unwrap();
					if let Some(handle) = state.handles.get(index) {
						return handle.clone();
					}
					Arc::clone(&state.connect_notify)
				};
				notify.notified().await;
			}
		}
	}

	impl Transport for WireFaultTransport {
		fn connect(&self) -> BoxFuture<'static, Result<Box<dyn Connection>, String>> {
			let state = Arc::clone(&self.state);
			Box::pin(async move {
				let (sent_tx, sent_rx) = tokio::sync::mpsc::unbounded_channel();
				let (incoming_tx, incoming_rx) = tokio::sync::mpsc::unbounded_channel();
				let handle = WireConnHandle {
					sent_rx: Arc::new(tokio::sync::Mutex::new(sent_rx)),
					incoming_tx,
				};
				let notify = {
					let mut guard = state.lock().unwrap();
					guard.handles.push(handle);
					Arc::clone(&guard.connect_notify)
				};
				notify.notify_waiters();
				Ok(Box::new(WireFaultConn {
					sent_tx,
					incoming_rx: Arc::new(tokio::sync::Mutex::new(incoming_rx)),
				}) as Box<dyn Connection>)
			})
		}
	}

	#[tokio::test(start_paused = true)]
	async fn wire_connection_uses_per_connection_schema_cache_and_tracks_wire_stats() {
		start();
		tokio::task::LocalSet::new()
			.run_until(async {
				let transport = WireFaultTransport::default();
				let client = LiveClient::new(&ClientConfig::new(), Arc::new(transport.clone()));

				// Connection 0: fresh server-side schema caches synchronized with client.
				let conn0 = transport.wait_connection(0).await;
				let mut inbound_cache = leptoskit_wire::SchemaCache::new();
				let mut outbound_cache = leptoskit_wire::SchemaCache::new();

				let hello_bytes = conn0.next_binary().await;
				let hello: ClientFrame =
					decode_wire_frame_cached(&mut inbound_cache, &hello_bytes).unwrap();
				assert!(matches!(hello, ClientFrame::Hello { resume: None }));

				let (sub_a, mut rx_a) = client.subscribe("notes", json!({ "room": "a" }));
				let first_sub_wire = conn0.next_binary().await;
				assert!(matches!(
					decode_wire_frame_cached::<ClientFrame>(&mut inbound_cache, &first_sub_wire)
						.unwrap(),
					ClientFrame::Sub { id, .. } if id == sub_a
				));

				let (sub_b, _rx_b) = client.subscribe("notes", json!({ "room": "b" }));
				let second_sub_wire = conn0.next_binary().await;
				assert!(matches!(
					decode_wire_frame_cached::<ClientFrame>(&mut inbound_cache, &second_sub_wire)
						.unwrap(),
					ClientFrame::Sub { id, .. } if id == sub_b
				));
				assert!(
					second_sub_wire.len() <= first_sub_wire.len(),
					"cached schema should keep second identical Sub compact ({} vs {})",
					second_sub_wire.len(),
					first_sub_wire.len()
				);

				let done_frame = ServerFrame::Done {
					request: sub_a,
					ok: Some(json!([{ "id": "1", "body": "alpha" }])),
					err: None,
					version: 1,
				};
				conn0.send_binary(
					encode_wire_frame_cached(&mut outbound_cache, &done_frame).unwrap(),
				);
				assert_eq!(
					rx_a.next().await,
					Some(Update::Ok(json!([{ "id": "1", "body": "alpha" }])))
				);

				let t1 = ServerFrame::Transition(Transition {
					from: 1,
					to: 2,
					full: false,
					updates: vec![crate::live::SubscriptionUpdate {
						id: sub_a,
						update: Update::Ok(json!([{ "id": "1", "body": "beta" }])),
					}],
				});
				let t2 = ServerFrame::Transition(Transition {
					from: 2,
					to: 3,
					full: false,
					updates: vec![crate::live::SubscriptionUpdate {
						id: sub_a,
						update: Update::Ok(json!([{ "id": "1", "body": "gamma" }])),
					}],
				});
				let t1_bytes = encode_wire_frame_cached(&mut outbound_cache, &t1).unwrap();
				let t2_bytes = encode_wire_frame_cached(&mut outbound_cache, &t2).unwrap();
				conn0.send_binary(t1_bytes);
				conn0.send_binary(t2_bytes);
				assert_eq!(
					rx_a.next().await,
					Some(Update::Ok(json!([{ "id": "1", "body": "beta" }])))
				);
				assert_eq!(
					rx_a.next().await,
					Some(Update::Ok(json!([{ "id": "1", "body": "gamma" }])))
				);

				let stats0 = client.wire_stats();
				assert!(stats0.tx_bytes > 0);
				assert!(stats0.rx_bytes > 0);

				// Reconnect: fresh server caches must decode client's frames without desync.
				conn0.close();
				let conn1 = transport.wait_connection(1).await;
				let mut reconnect_in_cache = leptoskit_wire::SchemaCache::new();
				let mut reconnect_out_cache = leptoskit_wire::SchemaCache::new();

				let reconnect_hello = conn1.next_binary().await;
				assert!(matches!(
					decode_wire_frame_cached::<ClientFrame>(
						&mut reconnect_in_cache,
						&reconnect_hello
					)
					.unwrap(),
					ClientFrame::Hello {
						resume: Some(Resume { version: 3, .. })
					}
				));
				let reconnect_sub = conn1.next_binary().await;
				assert!(matches!(
					decode_wire_frame_cached::<ClientFrame>(
						&mut reconnect_in_cache,
						&reconnect_sub
					)
					.unwrap(),
					ClientFrame::Sub { id, .. } if id == sub_b
				));

				let t3 = ServerFrame::Transition(Transition {
					from: 3,
					to: 4,
					full: false,
					updates: vec![crate::live::SubscriptionUpdate {
						id: sub_a,
						update: Update::Ok(json!([{ "id": "1", "body": "delta" }])),
					}],
				});
				conn1.send_binary(encode_wire_frame_cached(&mut reconnect_out_cache, &t3).unwrap());
				assert_eq!(
					rx_a.next().await,
					Some(Update::Ok(json!([{ "id": "1", "body": "delta" }])))
				);

				let stats1 = client.wire_stats();
				assert!(stats1.tx_bytes > stats0.tx_bytes);
				assert!(stats1.rx_bytes > stats0.rx_bytes);
			})
			.await;
	}

	#[tokio::test(start_paused = true)]
	async fn multi_route_active_origin_syncs_on_failover_and_upgrade() {
		start();
		tokio::task::LocalSet::new()
			.run_until(async {
				let lan_tx = FaultTransport::default();
				let public_tx = FaultTransport::default();
				let preflight = ScriptedPreflight::default();
				preflight.set("lan", PreflightRule::Err("lan offline".to_owned()));
				preflight.set(
					"public",
					PreflightRule::Ok {
						delay: Duration::ZERO,
						env_id: None,
					},
				);

				let active_origin = Arc::new(RwLock::new(None));
				let endpoints = vec![
					super::super::routes::RouteEndpoint::new(
						"lan",
						"https://macbook.local:4242/",
						super::super::routes::RouteKind::Lan,
					),
					super::super::routes::RouteEndpoint::new(
						"public",
						"https://api.example.com/",
						super::super::routes::RouteKind::Public,
					),
				];
				let multi = super::super::routes::MultiRouteTransport::new(
					endpoints,
					super::super::routes::RoutePolicy::default(),
					Arc::new(preflight.clone()),
					make_route_dialer(vec![("lan", lan_tx.clone()), ("public", public_tx.clone())]),
				)
				.with_active_origin(Arc::clone(&active_origin));

				let client = LiveClient::new(&ClientConfig::new(), Arc::new(multi));
				let pub_conn = public_tx.wait_connection(0).await;
				assert!(matches!(
					pub_conn.next_sent().await,
					ClientFrame::Hello { .. }
				));
				pub_conn.server_says(&welcome(30, None));
				assert_eq!(
					active_origin.read().unwrap().as_deref(),
					Some("https://api.example.com")
				);

				// LAN recovers and cuts over make-before-break -> active_origin follows.
				preflight.set(
					"lan",
					PreflightRule::Ok {
						delay: Duration::ZERO,
						env_id: None,
					},
				);
				client.notify_network_change();
				pub_conn.server_says(&ServerFrame::Pong);
				let lan_conn = lan_tx.wait_connection(0).await;
				assert!(matches!(
					lan_conn.next_sent().await,
					ClientFrame::Hello { .. }
				));
				assert_eq!(
					active_origin.read().unwrap().as_deref(),
					Some("https://macbook.local:4242")
				);
			})
			.await;
	}
}

#[cfg(test)]
mod service_urls {
	use super::events_url;
	use super::frames_url;
	use super::live_mount;
	use super::socket_url;
	use super::url_origin;
	use crate::client::services::service_origin;

	#[test]
	fn a_services_socket_lives_under_its_prefix_on_the_apps_origin() {
		let origin = service_origin(Some("https://app.example/"), "analytics");
		assert_eq!(origin, "https://app.example/_leptoskit/services/analytics");
		let url = socket_url(&origin, crate::live::LIVE_PATH);
		assert_eq!(url, "wss://app.example/_leptoskit/services/analytics/live");
		assert_eq!(url_origin(&url), Some("wss://app.example"));
		assert_eq!(
			socket_url(
				&service_origin(Some("http://127.0.0.1:3000"), "a"),
				crate::live::LIVE_PATH
			),
			"ws://127.0.0.1:3000/_leptoskit/services/a/live"
		);
		assert_eq!(
			url_origin("ws://127.0.0.1:3000/live"),
			Some("ws://127.0.0.1:3000")
		);
		assert_eq!(url_origin("wss://app.example"), Some("wss://app.example"));

		assert_eq!(url_origin("/live"), None);
		assert_eq!(url_origin("wss:///live"), None);
	}

	#[test]
	fn a_configured_live_mount_replaces_the_default() {
		assert_eq!(
			socket_url("https://app.example", "/realtime"),
			"wss://app.example/realtime"
		);
		assert_eq!(
			socket_url("http://127.0.0.1:3000/", "rt/live/"),
			"ws://127.0.0.1:3000/rt/live"
		);
		assert_eq!(socket_url("", "/live"), "/live");
		// A mount given without its leading slash is still one mount.
		assert_eq!(
			socket_url("wss://app.example", "rt"),
			"wss://app.example/rt"
		);
		assert_eq!(live_mount(""), "/live");
		assert_eq!(live_mount("live"), "/live");
		assert_eq!(live_mount("/realtime/"), "/realtime");
	}

	#[test]
	fn the_event_stream_and_frame_posts_follow_the_live_mount() {
		let base = "https://app.example/realtime";
		assert_eq!(events_url(base), "https://app.example/realtime/events");
		assert_eq!(
			frames_url(base, "42"),
			"https://app.example/realtime/frames?connection=42"
		);
		assert_eq!(
			events_url("http://a.test/live"),
			"http://a.test/live/events"
		);
	}
}
