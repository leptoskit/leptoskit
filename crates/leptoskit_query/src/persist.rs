//! Compressed persistent read cache (`LKW v1 + LZ4`).
//!
//! [`QueryClient::persist_with`] loads a persisted snapshot on cold start,
//! hydrates named codec-enabled queries without echoing writes back to storage,
//! and coalesces subsequent cache updates behind a sliding debounce window so
//! active streams perform zero disk writes until activity settles, the window
//! blurs, or [`PersistHandle::flush`] is called.

use std::fmt;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering;
use std::time::Duration;

use futures::FutureExt;
use futures::channel::oneshot;
use futures::future::Shared;
use futures::lock::Mutex as AsyncMutex;
use parking_lot::Mutex;
use serde::Deserialize;
use serde::Serialize;

use crate::cache::CacheEvent;
use crate::cancel::CancelToken;
use crate::client::QueryClient;
use crate::filters::QueryFilter;
use crate::hydration::DehydratedQuery;
use crate::hydration::DehydratedState;
use crate::listeners::Subscription;
use crate::listeners::spawn;
use crate::managers::FocusManager;
use crate::managers::install_browser_listeners;
use crate::options::GcTime;
use crate::retry::until_cancelled;
use crate::time::BoxFuture;
use crate::time::millis;
use crate::time::now_ms;
use crate::time::try_sleep;

/// Envelope format version embedded in persisted cache snapshots.
pub const PERSIST_FORMAT_VERSION: u32 = 1;

/// Default maximum encoded snapshot size in bytes (32 MiB).
pub const DEFAULT_MAX_PERSIST_BYTES: usize = 32 * 1024 * 1024;

/// Default debounce window for coalescing cache updates before writing to
/// storage (1 second).
pub const DEFAULT_PERSIST_DEBOUNCE: Duration = Duration::from_millis(1_000);

/// Default maximum age for persisted cache entries (24 hours).
pub const DEFAULT_MAX_PERSIST_AGE: Duration = Duration::from_hours(24);

/// Backing byte store for [`QueryClient::persist_with`].
///
/// Implement this over any durable medium — IndexedDB or OPFS in the browser,
/// `leptoskit_plugin_store` or a file on native targets, or
/// [`MemoryCacheStorage`] in tests.
pub trait CacheStorage: Send + Sync + 'static {
	/// Loads the previously saved snapshot bytes, if any.
	fn load(&self) -> BoxFuture<'static, Option<Vec<u8>>>;

	/// Atomically replaces the stored snapshot with `bytes`.
	fn save(&self, bytes: Vec<u8>) -> BoxFuture<'static, ()>;

	/// Deletes any stored snapshot.
	fn remove(&self) -> BoxFuture<'static, ()>;
}

/// An in-memory [`CacheStorage`] for tests and ephemeral sessions.
///
/// Cloning shares the same underlying byte buffer and write counter.
#[derive(Clone, Default)]
pub struct MemoryCacheStorage {
	inner: Arc<Mutex<Option<Vec<u8>>>>,
	writes: Arc<AtomicUsize>,
}

impl MemoryCacheStorage {
	/// Creates an empty in-memory store.
	#[must_use]
	pub fn new() -> Self {
		Self::default()
	}

	/// Creates an in-memory store pre-populated with `bytes`.
	#[must_use]
	pub fn with_bytes(bytes: Vec<u8>) -> Self {
		Self {
			inner: Arc::new(Mutex::new(Some(bytes))),
			writes: Arc::new(AtomicUsize::new(0)),
		}
	}

	/// Returns a clone of the currently stored bytes, if any.
	#[must_use]
	pub fn bytes(&self) -> Option<Vec<u8>> {
		self.inner.lock().clone()
	}

	/// Returns how many times [`CacheStorage::save`] has been called.
	#[must_use]
	pub fn write_count(&self) -> usize {
		self.writes.load(Ordering::SeqCst)
	}
}

impl fmt::Debug for MemoryCacheStorage {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.debug_struct("MemoryCacheStorage")
			.field("bytes", &self.inner.lock().as_ref().map(Vec::len))
			.field("write_count", &self.writes.load(Ordering::SeqCst))
			.finish()
	}
}

impl CacheStorage for MemoryCacheStorage {
	fn load(&self) -> BoxFuture<'static, Option<Vec<u8>>> {
		let bytes = self.inner.lock().clone();
		Box::pin(std::future::ready(bytes))
	}

	fn save(&self, bytes: Vec<u8>) -> BoxFuture<'static, ()> {
		*self.inner.lock() = Some(bytes);
		self.writes.fetch_add(1, Ordering::SeqCst);
		Box::pin(std::future::ready(()))
	}

	fn remove(&self) -> BoxFuture<'static, ()> {
		*self.inner.lock() = None;
		Box::pin(std::future::ready(()))
	}
}

/// Configuration for [`QueryClient::persist_with`].
#[derive(Clone, Debug)]
pub struct PersistOptions {
	/// Application schema version or cache buster. A stored snapshot with a
	/// different buster is discarded cleanly on startup. Defaults to `""`.
	pub buster: String,
	/// Maximum age of persisted queries. Entries older than `max_age` are
	/// dropped on both hydrate and encode. Defaults to 24 hours.
	pub max_age: Duration,
	/// Maximum encoded snapshot size in bytes. When exceeded, the oldest
	/// entries by `data_updated_at` are evicted first until the encoded frame
	/// fits within `max_bytes`. Defaults to [`DEFAULT_MAX_PERSIST_BYTES`].
	pub max_bytes: usize,
	/// Sliding debounce window for coalescing cache updates into a single
	/// write. Defaults to [`DEFAULT_PERSIST_DEBOUNCE`].
	pub debounce: Duration,
	/// Selects which queries participate in persistence. Defaults to
	/// [`QueryFilter::all`].
	pub filter: QueryFilter,
}

impl Default for PersistOptions {
	fn default() -> Self {
		Self {
			buster: String::new(),
			max_age: DEFAULT_MAX_PERSIST_AGE,
			max_bytes: DEFAULT_MAX_PERSIST_BYTES,
			debounce: DEFAULT_PERSIST_DEBOUNCE,
			filter: QueryFilter::all(),
		}
	}
}

impl PersistOptions {
	/// Default persistence options.
	#[must_use]
	pub fn new() -> Self {
		Self::default()
	}

	/// Sets the cache buster string (for example an app or schema version).
	#[must_use]
	pub fn with_buster(mut self, buster: impl Into<String>) -> Self {
		self.buster = buster.into();
		self
	}

	/// Sets the maximum age of persisted entries.
	#[must_use]
	pub fn with_max_age(mut self, max_age: Duration) -> Self {
		self.max_age = max_age;
		self
	}

	/// Sets the maximum encoded snapshot size in bytes.
	#[must_use]
	pub fn with_max_bytes(mut self, max_bytes: usize) -> Self {
		self.max_bytes = max_bytes;
		self
	}

	/// Sets the sliding debounce window before writing updates to storage.
	#[must_use]
	pub fn with_debounce(mut self, debounce: Duration) -> Self {
		self.debounce = debounce;
		self
	}

	/// Sets the filter selecting which queries are persisted.
	#[must_use]
	pub fn with_filter(mut self, filter: QueryFilter) -> Self {
		self.filter = filter;
		self
	}
}

/// Borrowed view used to serialize a snapshot without cloning query payloads.
#[derive(Serialize)]
#[serde(rename = "PersistEnvelope")]
struct PersistEnvelopeRef<'a> {
	version: u32,
	buster: &'a str,
	saved_at: u64,
	queries: &'a [&'a DehydratedQuery],
}

/// Owned envelope decoded from storage.
#[derive(Debug, Deserialize, Serialize)]
struct PersistEnvelope {
	version: u32,
	buster: String,
	saved_at: u64,
	queries: Vec<DehydratedQuery>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct PayloadDigest {
	len: usize,
	hash: u64,
}

impl PayloadDigest {
	fn of(bytes: &[u8]) -> Self {
		Self {
			len: bytes.len(),
			hash: fnv1a_bytes(FNV_OFFSET_BASIS, bytes),
		}
	}
}

const FNV_OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;

fn fnv1a_bytes(mut hash: u64, bytes: &[u8]) -> u64 {
	for &byte in bytes {
		hash ^= u64::from(byte);
		hash = hash.wrapping_mul(FNV_PRIME);
	}
	hash
}

fn fnv1a_u64(hash: u64, value: u64) -> u64 {
	fnv1a_bytes(hash, &value.to_le_bytes())
}

fn fnv1a_str(hash: u64, value: &str) -> u64 {
	let hash = fnv1a_u64(hash, value.len() as u64);
	fnv1a_bytes(hash, value.as_bytes())
}

fn fnv1a_json(hash: u64, value: &serde_json::Value) -> u64 {
	match value {
		serde_json::Value::Null => fnv1a_bytes(hash, &[0]),
		serde_json::Value::Bool(flag) => fnv1a_bytes(hash, &[1, u8::from(*flag)]),
		serde_json::Value::Number(number) => {
			if let Some(unsigned) = number.as_u64() {
				fnv1a_u64(fnv1a_bytes(hash, &[2]), unsigned)
			} else if let Some(signed) = number.as_i64() {
				fnv1a_bytes(fnv1a_bytes(hash, &[3]), &signed.to_le_bytes())
			} else if let Some(float) = number.as_f64() {
				fnv1a_u64(fnv1a_bytes(hash, &[4]), float.to_bits())
			} else {
				fnv1a_str(fnv1a_bytes(hash, &[5]), &number.to_string())
			}
		}
		serde_json::Value::String(text) => fnv1a_str(fnv1a_bytes(hash, &[6]), text),
		serde_json::Value::Array(items) => {
			let mut hash = fnv1a_u64(fnv1a_bytes(hash, &[7]), items.len() as u64);
			for item in items {
				hash = fnv1a_json(hash, item);
			}
			hash
		}
		serde_json::Value::Object(entries) => {
			let mut hash = fnv1a_u64(fnv1a_bytes(hash, &[8]), entries.len() as u64);
			for (key, item) in entries {
				hash = fnv1a_str(hash, key);
				hash = fnv1a_json(hash, item);
			}
			hash
		}
	}
}

fn queries_digest(queries: &[&DehydratedQuery]) -> PayloadDigest {
	let mut hash = fnv1a_u64(FNV_OFFSET_BASIS, queries.len() as u64);
	for query in queries {
		hash = fnv1a_u64(hash, query.scope.raw());
		hash = fnv1a_str(hash, &query.scope_name);
		hash = fnv1a_str(hash, &query.key);
		hash = fnv1a_u64(hash, query.key_hash);
		hash = fnv1a_u64(hash, query.data_updated_at);
		hash = fnv1a_json(hash, &query.data);
	}
	PayloadDigest {
		len: queries.len(),
		hash,
	}
}

fn sort_queries(queries: &[DehydratedQuery]) -> Vec<&DehydratedQuery> {
	let mut sorted: Vec<&DehydratedQuery> = queries.iter().collect();
	sorted.sort_by(|left, right| {
		right
			.data_updated_at
			.cmp(&left.data_updated_at)
			.then_with(|| left.scope.cmp(&right.scope))
			.then_with(|| left.key_hash.cmp(&right.key_hash))
	});
	sorted
}

fn encode_envelope(buster: &str, saved_at: u64, queries: &[&DehydratedQuery]) -> Option<Vec<u8>> {
	let envelope = PersistEnvelopeRef {
		version: PERSIST_FORMAT_VERSION,
		buster,
		saved_at,
		queries,
	};
	leptoskit_wire::to_bytes_with(&envelope, leptoskit_wire::Options::lz4()).ok()
}

fn encode_sorted_snapshot(
	queries: &[&DehydratedQuery],
	buster: &str,
	saved_at: u64,
	max_bytes: usize,
) -> Option<Vec<u8>> {
	let full = encode_envelope(buster, saved_at, queries)?;
	if full.len() <= max_bytes {
		return Some(full);
	}

	if queries.is_empty() {
		return None;
	}

	let mut lo = 0;
	let mut hi = queries.len() - 1;
	let mut best: Option<Vec<u8>> = None;

	while lo <= hi {
		let mid = lo + (hi - lo) / 2;
		let candidate = encode_envelope(buster, saved_at, &queries[..mid])?;
		if candidate.len() <= max_bytes {
			best = Some(candidate);
			lo = mid + 1;
		} else {
			if mid == 0 {
				break;
			}
			hi = mid - 1;
		}
	}

	best
}

fn decode_limits() -> leptoskit_wire::Limits {
	let mut limits = leptoskit_wire::Limits::default();
	limits.max_frame_bytes = limits.max_frame_bytes.max(DEFAULT_MAX_PERSIST_BYTES);
	limits.max_uncompressed_bytes = limits
		.max_uncompressed_bytes
		.max(DEFAULT_MAX_PERSIST_BYTES.saturating_mul(4));
	limits
}

fn is_expired(timestamp_ms: u64, max_age: Duration, now_ms: u64) -> bool {
	now_ms.saturating_sub(timestamp_ms) >= millis(max_age)
}

fn retain_fresh(queries: &mut Vec<DehydratedQuery>, max_age: Duration, now_ms: u64) {
	queries.retain(|query| !is_expired(query.data_updated_at, max_age, now_ms));
}

/// Encodes `state` into a compressed `LKW v1 + LZ4` binary snapshot.
///
/// Entries are ordered newest-first by `data_updated_at`. If the encoded frame
/// exceeds `max_bytes`, the oldest entries are evicted first until the encoded
/// frame fits within `max_bytes`. Returns `None` if serialization fails or even
/// an empty envelope exceeds `max_bytes`.
#[must_use]
pub fn encode_snapshot(
	state: &DehydratedState,
	buster: &str,
	saved_at: u64,
	max_bytes: usize,
) -> Option<Vec<u8>> {
	let queries = sort_queries(&state.queries);
	encode_sorted_snapshot(&queries, buster, saved_at, max_bytes)
}

fn decode_snapshot_meta(
	bytes: &[u8],
	buster: &str,
	max_age: Duration,
	now_ms: u64,
) -> Option<(DehydratedState, u64, bool)> {
	let limits = decode_limits();
	let mut envelope: PersistEnvelope =
		leptoskit_wire::from_bytes_with(bytes, None, &limits, false).ok()?;

	if envelope.version != PERSIST_FORMAT_VERSION || envelope.buster != buster {
		return None;
	}

	if is_expired(envelope.saved_at, max_age, now_ms) {
		return None;
	}

	let before = envelope.queries.len();
	retain_fresh(&mut envelope.queries, max_age, now_ms);
	let dropped_expired = envelope.queries.len() != before;
	Some((
		DehydratedState {
			queries: envelope.queries,
		},
		envelope.saved_at,
		dropped_expired,
	))
}

/// Decodes a `LKW v1 + LZ4` binary snapshot produced by [`encode_snapshot`].
///
/// Returns `None` if `bytes` are corrupt, the format version does not match
/// [`PERSIST_FORMAT_VERSION`], `buster` does not match, or the snapshot's
/// `saved_at` timestamp is older than `max_age` at `now_ms`. Individual entries
/// older than `max_age` are dropped from the returned state.
#[must_use]
pub fn decode_snapshot(
	bytes: &[u8],
	buster: &str,
	max_age: Duration,
	now_ms: u64,
) -> Option<DehydratedState> {
	decode_snapshot_meta(bytes, buster, max_age, now_ms).map(|(state, _, _)| state)
}

/// RAII guard that resets `hydrating` even if hydration unwinds.
struct HydratingGuard<'a>(&'a AtomicBool);

impl Drop for HydratingGuard<'_> {
	fn drop(&mut self) {
		self.0.store(false, Ordering::SeqCst);
	}
}

struct WrittenSnapshot {
	bytes_digest: PayloadDigest,
	content_digest: Option<PayloadDigest>,
	saved_at: u64,
}

struct PersistInner {
	client: QueryClient,
	storage: Arc<dyn CacheStorage>,
	options: PersistOptions,
	hydrating: AtomicBool,
	stopped: AtomicBool,
	dirty: AtomicBool,
	generation: AtomicU64,
	pending_debounce: Mutex<Option<CancelToken>>,
	last_written: Mutex<Option<WrittenSnapshot>>,
	save_lock: AsyncMutex<()>,
	ready: Shared<BoxFuture<'static, ()>>,
}

impl PersistInner {
	fn schedule_debounced(self: &Arc<Self>) {
		if self.stopped.load(Ordering::Acquire) {
			return;
		}

		let generation = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
		self.dirty.store(true, Ordering::SeqCst);

		let token = CancelToken::new();
		if let Some(previous) = self.pending_debounce.lock().replace(token.clone()) {
			previous.cancel();
		}

		let debounce = self.options.debounce;
		let inner = Arc::clone(self);
		spawn(async move {
			if until_cancelled(&token, try_sleep(debounce)).await.is_none() {
				return;
			}
			inner.write_if_current(generation).await;
		});
	}

	async fn write_if_current(&self, expected_generation: u64) {
		self.ready.clone().await;
		if self.stopped.load(Ordering::Acquire) {
			return;
		}

		let _guard = self.save_lock.lock().await;
		if self.stopped.load(Ordering::Acquire) {
			return;
		}
		if self.generation.load(Ordering::SeqCst) != expected_generation {
			return;
		}
		if !self.dirty.swap(false, Ordering::SeqCst) {
			return;
		}

		self.save_now().await;
	}

	async fn flush_dirty(&self) {
		self.ready.clone().await;
		if self.stopped.load(Ordering::Acquire) || !self.dirty.load(Ordering::SeqCst) {
			return;
		}

		if let Some(token) = self.pending_debounce.lock().take() {
			token.cancel();
		}

		let _guard = self.save_lock.lock().await;
		if self.stopped.load(Ordering::Acquire) {
			return;
		}

		self.generation.fetch_add(1, Ordering::SeqCst);
		if !self.dirty.swap(false, Ordering::SeqCst) {
			return;
		}

		self.save_now().await;
	}

	async fn flush_force(&self) {
		self.ready.clone().await;
		if self.stopped.load(Ordering::Acquire) {
			return;
		}

		if let Some(token) = self.pending_debounce.lock().take() {
			token.cancel();
		}

		let _guard = self.save_lock.lock().await;
		if self.stopped.load(Ordering::Acquire) {
			return;
		}

		self.generation.fetch_add(1, Ordering::SeqCst);
		self.dirty.store(false, Ordering::SeqCst);
		self.save_now().await;
	}

	async fn save_now(&self) {
		let now = now_ms();
		let mut state = self.client.dehydrate_persistable(&self.options.filter);
		retain_fresh(&mut state.queries, self.options.max_age, now);

		let sorted = sort_queries(&state.queries);
		let content_digest = queries_digest(&sorted);
		let max_updated_at = sorted.first().map_or(0, |query| query.data_updated_at);

		if self.last_written.lock().as_ref().is_some_and(|last| {
			last.content_digest == Some(content_digest) && max_updated_at <= last.saved_at
		}) {
			return;
		}

		let Some(bytes) =
			encode_sorted_snapshot(&sorted, &self.options.buster, now, self.options.max_bytes)
		else {
			return;
		};

		let bytes_digest = PayloadDigest::of(&bytes);
		if self
			.last_written
			.lock()
			.as_ref()
			.is_some_and(|last| last.bytes_digest == bytes_digest)
		{
			return;
		}

		self.storage.save(bytes).await;
		*self.last_written.lock() = Some(WrittenSnapshot {
			bytes_digest,
			content_digest: Some(content_digest),
			saved_at: now,
		});
	}

	fn matches_filter_ids(&self, scope: crate::key::ScopeId, key_hash: u64) -> bool {
		self.options
			.filter
			.scope
			.is_none_or(|expected| expected == scope)
			&& self
				.options
				.filter
				.key_hash
				.is_none_or(|expected| expected == key_hash)
	}
}

/// A live cache-persistence binding returned by [`QueryClient::persist_with`].
///
/// Dropping this handle stops persistence cleanly: cache and focus listeners
/// are unsubscribed and any pending debounced write is cancelled.
#[must_use = "dropping a PersistHandle stops cache persistence"]
pub struct PersistHandle {
	inner: Arc<PersistInner>,
	_cache_sub: Subscription,
	_focus_sub: Subscription,
}

impl PersistHandle {
	/// Waits until the initial cold-start load and hydration from storage has
	/// completed.
	pub async fn ready(&self) {
		self.inner.ready.clone().await;
	}

	/// Cancels any pending debounce timer and writes the current persistable
	/// cache snapshot to storage immediately.
	pub async fn flush(&self) {
		self.inner.flush_force().await;
	}
}

impl Drop for PersistHandle {
	fn drop(&mut self) {
		self.inner.stopped.store(true, Ordering::Release);
		if let Some(token) = self.inner.pending_debounce.lock().take() {
			token.cancel();
		}
	}
}

impl fmt::Debug for PersistHandle {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.debug_struct("PersistHandle")
			.field("stopped", &self.inner.stopped.load(Ordering::Relaxed))
			.field("dirty", &self.inner.dirty.load(Ordering::Relaxed))
			.field("generation", &self.inner.generation.load(Ordering::Relaxed))
			.finish_non_exhaustive()
	}
}

impl QueryClient {
	/// Attaches compressed persistent read caching (`LKW v1 + LZ4`) backed by
	/// `storage`.
	///
	/// On startup this loads any existing snapshot, decodes it with
	/// [`decode_snapshot`], hydrates it with [`GcTime::Never`] while
	/// suppressing write echoes, and then marks [`PersistHandle::ready`].
	/// Subsequent updates and removals are debounced according to
	/// [`PersistOptions::debounce`], and dirty state is flushed automatically
	/// when [`FocusManager`] reports a blur (`focused == false`).
	pub fn persist_with(
		&self,
		storage: impl CacheStorage,
		options: PersistOptions,
	) -> PersistHandle {
		install_browser_listeners();

		let storage: Arc<dyn CacheStorage> = Arc::new(storage);
		let (ready_tx, ready_rx) = oneshot::channel::<()>();
		let ready: Shared<BoxFuture<'static, ()>> = ready_rx.map(|_| ()).boxed().shared();

		let inner = Arc::new(PersistInner {
			client: self.clone(),
			storage: Arc::clone(&storage),
			options,
			hydrating: AtomicBool::new(false),
			stopped: AtomicBool::new(false),
			dirty: AtomicBool::new(false),
			generation: AtomicU64::new(0),
			pending_debounce: Mutex::new(None),
			last_written: Mutex::new(None),
			save_lock: AsyncMutex::new(()),
			ready,
		});

		let cache_sub = {
			let inner = Arc::clone(&inner);
			let cache = Arc::clone(self.cache());
			self.subscribe(move |notification| {
				if inner.stopped.load(Ordering::Acquire) || inner.hydrating.load(Ordering::Acquire)
				{
					return;
				}
				if !inner.matches_filter_ids(notification.query.scope, notification.query.key_hash)
				{
					return;
				}

				match notification.event {
					CacheEvent::Updated => {
						let Some(query) =
							cache.unique(notification.query.scope, notification.query.key_hash)
						else {
							return;
						};
						if !query.is_scope_named() || !query.has_codec() {
							return;
						}
						inner.schedule_debounced();
					}
					CacheEvent::Removed => {
						inner.schedule_debounced();
					}
					CacheEvent::Added | CacheEvent::ObserverAdded | CacheEvent::ObserverRemoved => {
					}
				}
			})
		};

		let focus_sub = {
			let inner = Arc::clone(&inner);
			FocusManager::subscribe(move |focused| {
				if !focused
					&& !inner.stopped.load(Ordering::Acquire)
					&& inner.dirty.load(Ordering::SeqCst)
				{
					let inner = Arc::clone(&inner);
					spawn(async move {
						inner.flush_dirty().await;
					});
				}
			})
		};

		{
			let inner = Arc::clone(&inner);
			spawn(async move {
				let loaded = storage.load().await;
				if !inner.stopped.load(Ordering::Acquire)
					&& let Some(bytes) = loaded
					&& let Some((state, saved_at, dropped_expired)) = decode_snapshot_meta(
						&bytes,
						&inner.options.buster,
						inner.options.max_age,
						now_ms(),
					) {
					let content_digest = (!dropped_expired).then(|| {
						let sorted = sort_queries(&state.queries);
						queries_digest(&sorted)
					});
					*inner.last_written.lock() = Some(WrittenSnapshot {
						bytes_digest: PayloadDigest::of(&bytes),
						content_digest,
						saved_at,
					});
					inner.hydrating.store(true, Ordering::SeqCst);
					let _guard = HydratingGuard(&inner.hydrating);
					inner.client.hydrate_with_gc_time(state, GcTime::Never);
				}

				let _ = ready_tx.send(());
			});
		}

		PersistHandle {
			inner,
			_cache_sub: cache_sub,
			_focus_sub: focus_sub,
		}
	}
}

#[cfg(test)]
mod tests {
	use std::time::Duration;

	use super::*;
	use crate::key::ScopeId;

	fn sample_query(id: u64, updated_at: u64, data: serde_json::Value) -> DehydratedQuery {
		DehydratedQuery {
			scope: ScopeId::named("items"),
			scope_name: "items".to_owned(),
			key: format!("{id}"),
			key_hash: id,
			data,
			data_updated_at: updated_at,
		}
	}

	#[test]
	fn version_mismatch_returns_none() {
		let envelope = PersistEnvelope {
			version: PERSIST_FORMAT_VERSION + 1,
			buster: "v1".to_owned(),
			saved_at: 10_000,
			queries: vec![sample_query(1, 10_000, serde_json::json!({"ok": true}))],
		};
		let bytes = leptoskit_wire::to_bytes_with(&envelope, leptoskit_wire::Options::lz4())
			.expect("encodes envelope");
		assert!(decode_snapshot(&bytes, "v1", Duration::from_hours(24), 10_500).is_none());
	}

	#[test]
	fn corrupt_and_empty_bytes_return_none() {
		assert!(decode_snapshot(&[], "", Duration::from_hours(24), 1_000).is_none());
		assert!(
			decode_snapshot(
				b"not a valid wire frame",
				"",
				Duration::from_hours(24),
				1_000
			)
			.is_none()
		);
		assert!(
			decode_snapshot(
				&[0x4C, 0xFF, 0x00, 0x01],
				"",
				Duration::from_hours(24),
				1_000
			)
			.is_none()
		);
	}

	#[test]
	fn heterogeneous_json_values_round_trip_through_lkw_lz4() {
		let values = [
			serde_json::Value::Null,
			serde_json::json!(true),
			serde_json::json!(false),
			serde_json::json!(-42),
			serde_json::json!(3.25),
			serde_json::json!("hello world"),
			serde_json::json!([]),
			serde_json::json!([1, "two", null, {"nested": [true, 2.5]}]),
			serde_json::json!({}),
			serde_json::json!({"id": 9, "tags": ["a", "b"], "active": true}),
		];
		let state = DehydratedState {
			queries: values
				.iter()
				.enumerate()
				.map(|(idx, value)| sample_query(idx as u64, 50_000 + idx as u64, value.clone()))
				.collect(),
		};

		let bytes = encode_snapshot(&state, "v1", 60_000, DEFAULT_MAX_PERSIST_BYTES)
			.expect("encodes snapshot");
		let decoded =
			decode_snapshot(&bytes, "v1", Duration::from_hours(1), 65_000).expect("decodes");
		assert_eq!(decoded.queries.len(), values.len());

		// Newest-first ordering is preserved deterministically.
		for (idx, expected) in values.iter().enumerate() {
			let found = decoded
				.queries
				.iter()
				.find(|query| query.key_hash == idx as u64)
				.expect("query present");
			assert_eq!(&found.data, expected);
		}
	}

	#[test]
	fn encode_snapshot_zero_clone_matches_owned_envelope_byte_for_byte() {
		let unsorted = vec![
			sample_query(3, 50_000, serde_json::json!({"id": 3, "tags": ["x", "y"]})),
			sample_query(1, 50_002, serde_json::json!(["a", "b", 123])),
			sample_query(2, 50_000, serde_json::Value::Null),
			sample_query(4, 50_001, serde_json::json!("payload")),
		];
		let state = DehydratedState {
			queries: unsorted.clone(),
		};

		let mut expected_queries = unsorted;
		expected_queries.sort_by(|left, right| {
			right
				.data_updated_at
				.cmp(&left.data_updated_at)
				.then_with(|| left.scope.cmp(&right.scope))
				.then_with(|| left.key_hash.cmp(&right.key_hash))
		});
		let owned = PersistEnvelope {
			version: PERSIST_FORMAT_VERSION,
			buster: "v1".to_owned(),
			saved_at: 60_000,
			queries: expected_queries.clone(),
		};
		let expected_bytes = leptoskit_wire::to_bytes_with(&owned, leptoskit_wire::Options::lz4())
			.expect("encodes owned envelope");

		let actual_bytes = encode_snapshot(&state, "v1", 60_000, DEFAULT_MAX_PERSIST_BYTES)
			.expect("encodes borrowed snapshot");
		assert_eq!(actual_bytes, expected_bytes);

		let decoded = decode_snapshot(&actual_bytes, "v1", Duration::from_hours(1), 65_000)
			.expect("decodes snapshot");
		assert_eq!(decoded.queries, expected_queries);
	}
}
