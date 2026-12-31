//! Instant-first L0/L1/L2 CMS cache engine with:
//! - L0 zero-copy `Arc<CachedEntry>` memory cache (sub-microsecond reads);
//! - L1 `leptoskit_wire` (LKW v1 + LZ4) persistent local snapshots for instant
//!   rendering across cold restarts, terrible internet, and offline sessions;
//! - Singleflight request coalescing so stampeding readers trigger at most 1
//!   origin fetch per `(key, locale)`;
//! - Hard structural enforcement of [`FreshnessPolicy::LiveOnly`] (`no-stale`):
//!   `LiveOnly` entries are NEVER persisted to L1, NEVER hydrated from disk or
//!   SSR snapshot blobs, and NEVER returned stale from L0.

use std::collections::HashMap;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::RwLock;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering;
use std::time::Duration;
use std::time::SystemTime;
use std::time::UNIX_EPOCH;

use leptoskit_config::CmsCacheConfig;
use leptoskit_wire::Compression;
use leptoskit_wire::Options as WireOptions;
use serde::Deserialize;
use serde::Serialize;
use tokio::sync::watch;

use crate::freshness::CacheDecision;
use crate::freshness::FreshnessPolicy;
use crate::model::CmsSlotKey;
use crate::model::ContentEntry;
use crate::store::CmsError;
use crate::store::CmsOrigin;
use crate::store::InvalidationEvent;
use crate::store::OriginFetch;

/// Snapshot of L0/L1/L2 cache counters for observability, tests, and benchmarks.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CmsCacheStats {
	/// Reads satisfied immediately from L0 within `max_age`.
	pub l0_fresh_hits: u64,
	/// Reads painted immediately from L0 while stale (background SWR queued).
	pub l0_stale_hits: u64,
	/// Entries hydrated from an L1 persistent or SSR snapshot blob.
	pub l1_hydrations: u64,
	/// Reads that bypassed L0/L1 because the slot is `LiveOnly`.
	pub live_only_bypasses: u64,
	/// `LiveOnly` entries explicitly excluded from L1 persistence or hydration.
	pub live_only_persistence_skips: u64,
	/// Actual origin fetch requests issued (after singleflight coalescing).
	pub origin_fetches: u64,
	/// Origin fetches answered with `304 Not Modified`.
	pub not_modified_hits: u64,
	/// Concurrent callers coalesced onto an already in-flight origin fetch.
	pub coalesced_waiters: u64,
	/// Live push invalidation events applied to L0.
	pub push_invalidations: u64,
}

#[derive(Debug, Default)]
struct AtomicStats {
	l0_fresh_hits: AtomicU64,
	l0_stale_hits: AtomicU64,
	l1_hydrations: AtomicU64,
	live_only_bypasses: AtomicU64,
	live_only_persistence_skips: AtomicU64,
	origin_fetches: AtomicU64,
	not_modified_hits: AtomicU64,
	coalesced_waiters: AtomicU64,
	push_invalidations: AtomicU64,
}

impl AtomicStats {
	fn snapshot(&self) -> CmsCacheStats {
		CmsCacheStats {
			l0_fresh_hits: self.l0_fresh_hits.load(Ordering::Relaxed),
			l0_stale_hits: self.l0_stale_hits.load(Ordering::Relaxed),
			l1_hydrations: self.l1_hydrations.load(Ordering::Relaxed),
			live_only_bypasses: self.live_only_bypasses.load(Ordering::Relaxed),
			live_only_persistence_skips: self.live_only_persistence_skips.load(Ordering::Relaxed),
			origin_fetches: self.origin_fetches.load(Ordering::Relaxed),
			not_modified_hits: self.not_modified_hits.load(Ordering::Relaxed),
			coalesced_waiters: self.coalesced_waiters.load(Ordering::Relaxed),
			push_invalidations: self.push_invalidations.load(Ordering::Relaxed),
		}
	}
}

/// One cached entry inside L0 memory.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CachedEntry {
	/// The published CMS content entry.
	pub entry: ContentEntry,
	/// Unix timestamp in milliseconds when this entry was last validated against
	/// the origin.
	pub fetched_at_ms: u64,
	/// Effective freshness policy attached to this entry.
	pub policy: FreshnessPolicy,
}

/// Result of a synchronous, zero-await [`CmsClient::read_slot_instant`] lookup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InstantRead {
	/// Content is immediately ready to paint on frame 0 (sub-microsecond).
	Ready {
		/// Zero-copy shared entry payload.
		entry: Arc<CachedEntry>,
		/// `true` when painted from stale cache under `StaleWhileRevalidate`
		/// or `MaxStale`.
		stale: bool,
		/// `true` when a singleflight background revalidation was triggered.
		revalidating: bool,
	},
	/// Cache miss for a cacheable slot: caller should show compiled fallback
	/// immediately (or wait on SSR) while initial fetch runs.
	ColdMiss,
	/// Slot is `LiveOnly` (`no-stale`): stale cache was strictly bypassed.
	/// Caller MUST NOT display stale values — show delayed `.pending(...)` or
	/// `.unavailable(...)` until [`CmsClient::read_slot_live`] resolves.
	PendingLive,
}

/// Result of awaiting [`CmsClient::read_slot_live`] against the origin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LiveRead {
	/// Freshly validated content from origin (or fresh L0 hit for non-`LiveOnly`
	/// slots).
	Fresh(Arc<CachedEntry>),
	/// Published entry was not found at origin (caller uses compiled fallback or
	/// empty state).
	NotFound,
	/// Origin could not be reached and policy forbade serving stale data
	/// (always used for `LiveOnly` on network failure/offline).
	Unavailable(String),
}

/// Compact wire envelope persisted to L1 storage or embedded in SSR HTML
/// hydration payloads using `leptoskit_wire` (LKW v1 + LZ4).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CmsSnapshotEnvelope {
	/// Envelope format version.
	pub version: u32,
	/// Timestamp when snapshot was exported.
	pub exported_at_ms: u64,
	/// Non-`LiveOnly` cached entries.
	pub entries: Vec<CachedEntry>,
}

/// Encodes a [`CmsSnapshotEnvelope`] into compact `leptoskit_wire` LKW v1 + LZ4 bytes.
pub fn encode_snapshot_wire(envelope: &CmsSnapshotEnvelope) -> Result<Vec<u8>, CmsError> {
	let options = WireOptions {
		compression: Compression::Lz4,
		..WireOptions::default()
	};
	leptoskit_wire::to_bytes_with(envelope, options).map_err(|e| CmsError::Codec(e.to_string()))
}

/// Decodes a [`CmsSnapshotEnvelope`] from `leptoskit_wire` LKW v1 bytes.
pub fn decode_snapshot_wire(bytes: &[u8]) -> Result<CmsSnapshotEnvelope, CmsError> {
	leptoskit_wire::from_bytes(bytes).map_err(|e| CmsError::Codec(e.to_string()))
}

/// Persistent L1 snapshot storage abstraction (browser IndexedDB/localStorage,
/// mobile SQLite/file cache, desktop disk cache, or in-memory test store).
pub trait SnapshotStore: Send + Sync {
	/// Loads the last persisted LKW v1 + LZ4 snapshot blob, if present.
	fn load_bytes(&self) -> Result<Option<Vec<u8>>, CmsError>;
	/// Persists a new LKW v1 + LZ4 snapshot blob atomically.
	fn save_bytes(&self, bytes: &[u8]) -> Result<(), CmsError>;
}

/// In-memory [`SnapshotStore`] simulating persistent storage across cold client
/// restarts in tests and benchmarks.
#[derive(Debug, Default, Clone)]
pub struct MemorySnapshotStore {
	blob: Arc<RwLock<Option<Vec<u8>>>>,
}

impl MemorySnapshotStore {
	/// Creates an empty in-memory persistent snapshot store.
	#[must_use]
	pub fn new() -> Self {
		Self::default()
	}

	/// Returns the persisted byte length, if a snapshot has been written.
	#[must_use]
	pub fn byte_len(&self) -> usize {
		self.blob
			.read()
			.expect("snapshot lock")
			.as_ref()
			.map_or(0, Vec::len)
	}
}

impl SnapshotStore for MemorySnapshotStore {
	fn load_bytes(&self) -> Result<Option<Vec<u8>>, CmsError> {
		Ok(self.blob.read().expect("snapshot lock").clone())
	}

	fn save_bytes(&self, bytes: &[u8]) -> Result<(), CmsError> {
		*self.blob.write().expect("snapshot lock") = Some(bytes.to_vec());
		Ok(())
	}
}

/// Atomic file-backed [`SnapshotStore`] for desktop, server, and CLI L1 caches.
#[derive(Debug, Clone)]
pub struct FileSnapshotStore {
	path: PathBuf,
}

impl FileSnapshotStore {
	/// Creates a file-backed L1 snapshot store at `path`.
	#[must_use]
	pub fn new(path: impl AsRef<Path>) -> Self {
		Self {
			path: path.as_ref().to_path_buf(),
		}
	}
}

impl SnapshotStore for FileSnapshotStore {
	fn load_bytes(&self) -> Result<Option<Vec<u8>>, CmsError> {
		if !self.path.exists() {
			return Ok(None);
		}
		std::fs::read(&self.path)
			.map(Some)
			.map_err(|e| CmsError::StorageIo(e.to_string()))
	}

	fn save_bytes(&self, bytes: &[u8]) -> Result<(), CmsError> {
		if let Some(parent) = self.path.parent() {
			std::fs::create_dir_all(parent).map_err(|e| CmsError::StorageIo(e.to_string()))?;
		}
		let tmp = self.path.with_extension("lkw.tmp");
		std::fs::write(&tmp, bytes).map_err(|e| CmsError::StorageIo(e.to_string()))?;
		std::fs::rename(&tmp, &self.path).map_err(|e| CmsError::StorageIo(e.to_string()))?;
		Ok(())
	}
}

type CacheKey = (String, String);

/// Instant-first multi-tier CMS client combining L0 zero-copy memory cache,
/// L1 LKW+LZ4 persistent snapshots, singleflight coalescing, and L2 origin fetch.
pub struct CmsClient<O: CmsOrigin + 'static> {
	origin: Arc<O>,
	config: CmsCacheConfig,
	l0: Arc<RwLock<HashMap<CacheKey, Arc<CachedEntry>>>>,
	l1: Option<Arc<dyn SnapshotStore>>,
	inflight: Arc<Mutex<HashMap<CacheKey, watch::Receiver<bool>>>>,
	stats: Arc<AtomicStats>,
	clock_override_ms: Arc<AtomicU64>,
}

impl<O: CmsOrigin + 'static> Clone for CmsClient<O> {
	fn clone(&self) -> Self {
		Self {
			origin: Arc::clone(&self.origin),
			config: self.config.clone(),
			l0: Arc::clone(&self.l0),
			l1: self.l1.clone(),
			inflight: Arc::clone(&self.inflight),
			stats: Arc::clone(&self.stats),
			clock_override_ms: Arc::clone(&self.clock_override_ms),
		}
	}
}

impl<O: CmsOrigin + 'static> CmsClient<O> {
	/// Creates a new instant-first CMS client backed by `origin` and `config`.
	#[must_use]
	pub fn new(origin: Arc<O>, config: CmsCacheConfig) -> Self {
		Self {
			origin,
			config,
			l0: Arc::new(RwLock::new(HashMap::new())),
			l1: None,
			inflight: Arc::new(Mutex::new(HashMap::new())),
			stats: Arc::new(AtomicStats::default()),
			clock_override_ms: Arc::new(AtomicU64::new(0)),
		}
	}

	/// Attaches an L1 persistent snapshot store (used when `client_persist = true`).
	#[must_use]
	pub fn with_snapshot_store(mut self, store: Arc<dyn SnapshotStore>) -> Self {
		self.l1 = Some(store);
		self
	}

	/// Returns the active `[cms.cache]` configuration.
	#[must_use]
	pub const fn cache_config(&self) -> &CmsCacheConfig {
		&self.config
	}

	/// Returns a point-in-time snapshot of cache telemetry counters.
	#[must_use]
	pub fn stats(&self) -> CmsCacheStats {
		self.stats.snapshot()
	}

	/// Sets a deterministic mock clock in Unix milliseconds (pass `0` for wall clock).
	pub fn set_clock_ms(&self, unix_ms: u64) {
		self.clock_override_ms.store(unix_ms, Ordering::Relaxed);
	}

	/// Advances the deterministic mock clock by `delta_ms` (initializes from wall
	/// clock first if unset).
	pub fn advance_clock_ms(&self, delta_ms: u64) {
		let current = self.now_ms();
		self.clock_override_ms
			.store(current.saturating_add(delta_ms), Ordering::Relaxed);
	}

	fn now_ms(&self) -> u64 {
		let overridden = self.clock_override_ms.load(Ordering::Relaxed);
		if overridden > 0 {
			return overridden;
		}
		SystemTime::now()
			.duration_since(UNIX_EPOCH)
			.map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
	}

	/// Hydrates L0 from the attached L1 persistent snapshot store on cold boot.
	///
	/// **Safety guarantee:** any entry whose policy is `LiveOnly` OR whose key
	/// matches `[cms.cache].live_only_slots` is strictly skipped and NEVER
	/// hydrated into L0.
	pub fn hydrate_from_l1(&self) -> Result<usize, CmsError> {
		if !self.config.client_persist {
			return Ok(0);
		}
		let Some(store) = &self.l1 else {
			return Ok(0);
		};
		let Some(bytes) = store.load_bytes()? else {
			return Ok(0);
		};
		self.hydrate_from_wire_bytes(&bytes)
	}

	/// Exports all cacheable (non-`LiveOnly`) L0 entries as a compact LKW v1 +
	/// LZ4 byte blob for SSR HTML hydration or L1 disk persistence.
	pub fn export_wire_snapshot(&self) -> Result<Vec<u8>, CmsError> {
		let mut entries = Vec::new();
		let guard = self.l0.read().expect("l0 read lock");
		for cached in guard.values() {
			if cached.policy.forbids_stale() || self.config.is_live_only_slot(&cached.entry.key) {
				self.stats
					.live_only_persistence_skips
					.fetch_add(1, Ordering::Relaxed);
				continue;
			}
			entries.push((**cached).clone());
		}
		drop(guard);
		entries
			.sort_by(|a, b| (&a.entry.key, &a.entry.locale).cmp(&(&b.entry.key, &b.entry.locale)));

		let envelope = CmsSnapshotEnvelope {
			version: 1,
			exported_at_ms: self.now_ms(),
			entries,
		};
		encode_snapshot_wire(&envelope)
	}

	/// Persists all non-`LiveOnly` L0 entries to the attached L1 store.
	pub fn persist_to_l1(&self) -> Result<usize, CmsError> {
		if !self.config.client_persist {
			return Ok(0);
		}
		let Some(store) = &self.l1 else {
			return Ok(0);
		};
		let bytes = self.export_wire_snapshot()?;
		store.save_bytes(&bytes)?;
		Ok(bytes.len())
	}

	/// Hydrates L0 from an SSR or L1 LKW v1 + LZ4 byte blob, strictly rejecting
	/// any `LiveOnly` entry even if present in untrusted bytes.
	pub fn hydrate_from_wire_bytes(&self, bytes: &[u8]) -> Result<usize, CmsError> {
		let envelope = decode_snapshot_wire(bytes)?;
		let mut loaded = 0usize;
		let mut guard = self.l0.write().expect("l0 write lock");
		for entry in envelope.entries {
			if entry.policy.forbids_stale() || self.config.is_live_only_slot(&entry.entry.key) {
				self.stats
					.live_only_persistence_skips
					.fetch_add(1, Ordering::Relaxed);
				continue;
			}
			let cache_key = (entry.entry.key.clone(), entry.entry.locale.clone());
			guard.insert(cache_key, Arc::new(entry));
			loaded += 1;
		}
		self.stats
			.l1_hydrations
			.fetch_add(loaded as u64, Ordering::Relaxed);
		Ok(loaded)
	}

	/// Seeds L0 directly (for example from server-side SSR prefetching).
	///
	/// Refuses to cache `LiveOnly` slots in L0 so they can never accidentally
	/// serve stale data on a subsequent read.
	pub fn seed_entry(&self, entry: ContentEntry, policy: FreshnessPolicy) -> bool {
		let resolved = policy.resolve(&self.config, &entry.key);
		if resolved.forbids_stale() {
			self.stats
				.live_only_persistence_skips
				.fetch_add(1, Ordering::Relaxed);
			return false;
		}
		let cached = Arc::new(CachedEntry {
			fetched_at_ms: self.now_ms(),
			policy: resolved,
			entry,
		});
		let cache_key = (cached.entry.key.clone(), cached.entry.locale.clone());
		self.l0
			.write()
			.expect("l0 write lock")
			.insert(cache_key, cached);
		true
	}

	/// Performs a **zero-await, sub-microsecond** lookup for typed slot `slot`.
	///
	/// - Under `StaleWhileRevalidate`: returns [`InstantRead::Ready`] immediately
	///   (even when stale!) and schedules a coalesced background revalidation if
	///   a Tokio runtime is active and the entry is stale.
	/// - Under `MaxStale`: returns [`InstantRead::Ready`] while within the stale
	///   bound, or [`InstantRead::ColdMiss`] once expired.
	/// - Under `LiveOnly`: **always** returns [`InstantRead::PendingLive`] —
	///   stale cache is strictly forbidden.
	#[must_use]
	pub fn read_slot_instant<K: CmsSlotKey>(&self, slot: K, locale: &str) -> InstantRead {
		let policy = slot.freshness().resolve(&self.config, slot.key());
		self.read_key_instant(slot.key(), locale, policy)
	}

	/// Zero-await lookup by raw key + explicit [`FreshnessPolicy`] (internal and
	/// document-level helper; application UI code should use typed
	/// [`Self::read_slot_instant`]).
	#[must_use]
	pub fn read_key_instant(
		&self,
		key: &str,
		locale: &str,
		policy: FreshnessPolicy,
	) -> InstantRead {
		let resolved = policy.resolve(&self.config, key);
		if resolved.forbids_stale() {
			self.stats
				.live_only_bypasses
				.fetch_add(1, Ordering::Relaxed);
			return InstantRead::PendingLive;
		}

		let cached = {
			let guard = self.l0.read().expect("l0 read lock");
			guard.get(&(key.to_owned(), locale.to_owned())).cloned()
		};
		let Some(entry) = cached else {
			return InstantRead::ColdMiss;
		};

		let age_ms = self.now_ms().saturating_sub(entry.fetched_at_ms);
		match resolved.evaluate(Duration::from_millis(age_ms)) {
			CacheDecision::FreshHit => {
				self.stats.l0_fresh_hits.fetch_add(1, Ordering::Relaxed);
				InstantRead::Ready {
					entry,
					stale: false,
					revalidating: false,
				}
			}
			CacheDecision::StaleHitRevalidate => {
				self.stats.l0_stale_hits.fetch_add(1, Ordering::Relaxed);
				let revalidating =
					self.spawn_background_revalidate(key.to_owned(), locale.to_owned(), resolved);
				InstantRead::Ready {
					entry,
					stale: true,
					revalidating,
				}
			}
			CacheDecision::ExpiredMustFetch => InstantRead::ColdMiss,
			CacheDecision::MustFetchLive => {
				self.stats
					.live_only_bypasses
					.fetch_add(1, Ordering::Relaxed);
				InstantRead::PendingLive
			}
		}
	}

	/// Spawns a non-blocking background revalidation when running inside a Tokio
	/// runtime; returns `true` if a task was scheduled.
	fn spawn_background_revalidate(
		&self,
		key: String,
		locale: String,
		policy: FreshnessPolicy,
	) -> bool {
		let Ok(handle) = tokio::runtime::Handle::try_current() else {
			return false;
		};
		let client = self.clone();
		handle.spawn(async move {
			let _ = client.fetch_singleflight(&key, &locale, policy).await;
		});
		true
	}

	/// Awaits a fresh or coalesced read for typed slot `slot`.
	///
	/// - For `LiveOnly` slots: strictly bypasses L0/L1, hits origin with NO
	///   stale fallback, never stores into L0/L1, and returns
	///   [`LiveRead::Unavailable`] if the network fails or is offline.
	/// - For cacheable slots: returns fresh L0 hits immediately, or coalesces
	///   concurrent callers into one origin fetch with `ETag` `304 Not Modified`
	///   revalidation and persists updated snapshots to L1.
	pub async fn read_slot_live<K: CmsSlotKey>(&self, slot: K, locale: &str) -> LiveRead {
		let policy = slot.freshness().resolve(&self.config, slot.key());
		self.read_key_live(slot.key(), locale, policy).await
	}

	/// Async fetch for an explicit key + [`FreshnessPolicy`].
	pub async fn read_key_live(
		&self,
		key: &str,
		locale: &str,
		policy: FreshnessPolicy,
	) -> LiveRead {
		let resolved = policy.resolve(&self.config, key);

		if resolved.forbids_stale() {
			self.stats
				.live_only_bypasses
				.fetch_add(1, Ordering::Relaxed);
			self.stats.origin_fetches.fetch_add(1, Ordering::Relaxed);
			return match self.origin.fetch_published(key, locale, None).await {
				Ok(OriginFetch::Value(entry)) => LiveRead::Fresh(Arc::new(CachedEntry {
					entry: *entry,
					fetched_at_ms: self.now_ms(),
					policy: FreshnessPolicy::LiveOnly,
				})),
				Ok(OriginFetch::NotFound) => LiveRead::NotFound,
				Ok(OriginFetch::NotModified) => LiveRead::Unavailable(
					"origin returned 304 for live-only slot without conditional ETag".to_owned(),
				),
				Err(err) => LiveRead::Unavailable(err.to_string()),
			};
		}

		// Fast path: fresh L0 hit needs zero network work.
		if let Some(entry) = self
			.l0
			.read()
			.expect("l0 read lock")
			.get(&(key.to_owned(), locale.to_owned()))
			.cloned()
		{
			let age_ms = self.now_ms().saturating_sub(entry.fetched_at_ms);
			if resolved.evaluate(Duration::from_millis(age_ms)) == CacheDecision::FreshHit {
				self.stats.l0_fresh_hits.fetch_add(1, Ordering::Relaxed);
				return LiveRead::Fresh(entry);
			}
		}

		self.fetch_singleflight(key, locale, resolved).await
	}

	/// Singleflight-coalesced origin fetch for cacheable slots.
	async fn fetch_singleflight(
		&self,
		key: &str,
		locale: &str,
		policy: FreshnessPolicy,
	) -> LiveRead {
		struct InflightGuard {
			inflight: Arc<Mutex<HashMap<CacheKey, watch::Receiver<bool>>>>,
			key: CacheKey,
			tx: watch::Sender<bool>,
		}

		impl Drop for InflightGuard {
			fn drop(&mut self) {
				if let Ok(mut map) = self.inflight.lock() {
					map.remove(&self.key);
				}
				let _ = self.tx.send(true);
			}
		}

		enum FlightRole {
			Leader(InflightGuard),
			Waiter(watch::Receiver<bool>),
		}

		let cache_key = (key.to_owned(), locale.to_owned());

		let role = {
			let mut map = self.inflight.lock().expect("inflight lock");
			if let Some(existing) = map.get(&cache_key) {
				FlightRole::Waiter(existing.clone())
			} else {
				let (tx, rx) = watch::channel(false);
				map.insert(cache_key.clone(), rx);
				FlightRole::Leader(InflightGuard {
					inflight: Arc::clone(&self.inflight),
					key: cache_key.clone(),
					tx,
				})
			}
		};

		let _leader_guard = match role {
			FlightRole::Waiter(mut rx) => {
				self.stats.coalesced_waiters.fetch_add(1, Ordering::Relaxed);
				let _ = rx.wait_for(|&done| done).await;
				let after = self
					.l0
					.read()
					.expect("l0 read lock")
					.get(&cache_key)
					.cloned();
				return match after {
					Some(entry) => LiveRead::Fresh(entry),
					None => LiveRead::NotFound,
				};
			}
			FlightRole::Leader(guard) => guard,
		};

		let existing_entry = self
			.l0
			.read()
			.expect("l0 read lock")
			.get(&cache_key)
			.cloned();
		let etag = existing_entry.as_ref().map(|e| e.entry.etag.as_str());

		self.stats.origin_fetches.fetch_add(1, Ordering::Relaxed);
		let fetch_res = self.origin.fetch_published(key, locale, etag).await;

		match fetch_res {
			Ok(OriginFetch::Value(entry)) => {
				let cached = Arc::new(CachedEntry {
					entry: *entry,
					fetched_at_ms: self.now_ms(),
					policy,
				});
				self.l0
					.write()
					.expect("l0 write lock")
					.insert(cache_key.clone(), Arc::clone(&cached));
				let _ = self.persist_to_l1();
				LiveRead::Fresh(cached)
			}
			Ok(OriginFetch::NotModified) => {
				self.stats.not_modified_hits.fetch_add(1, Ordering::Relaxed);
				if let Some(prev) = existing_entry {
					let refreshed = Arc::new(CachedEntry {
						entry: prev.entry.clone(),
						fetched_at_ms: self.now_ms(),
						policy,
					});
					self.l0
						.write()
						.expect("l0 write lock")
						.insert(cache_key.clone(), Arc::clone(&refreshed));
					let _ = self.persist_to_l1();
					LiveRead::Fresh(refreshed)
				} else {
					LiveRead::NotFound
				}
			}
			Ok(OriginFetch::NotFound) => {
				self.l0.write().expect("l0 write lock").remove(&cache_key);
				LiveRead::NotFound
			}
			Err(err) => LiveRead::Unavailable(err.to_string()),
		}
	}

	/// Pre-warms a list of typed slots (e.g. during SSR or route prefetch).
	/// `LiveOnly` slots are intentionally skipped during prefetch so stale data
	/// is never cached ahead of time.
	pub async fn prefetch_slots<K: CmsSlotKey>(&self, slots: &[K], locale: &str) {
		for &slot in slots {
			let policy = slot.freshness().resolve(&self.config, slot.key());
			if policy.forbids_stale() {
				continue;
			}
			let _ = self.read_key_live(slot.key(), locale, policy).await;
		}
	}

	/// Applies a real-time push invalidation event immediately to L0 and L1.
	pub fn apply_invalidation(&self, event: InvalidationEvent) {
		self.stats
			.push_invalidations
			.fetch_add(1, Ordering::Relaxed);
		let mut changed = false;
		match event {
			InvalidationEvent::EntryPublished { key, locale, entry } => {
				if self.config.is_live_only_slot(&key) {
					self.l0
						.write()
						.expect("l0 write lock")
						.remove(&(key, locale));
					return;
				}
				let mut guard = self.l0.write().expect("l0 write lock");
				let policy = guard.get(&(key.clone(), locale.clone())).map_or_else(
					|| FreshnessPolicy::from_config(&self.config, &key),
					|existing| existing.policy,
				);
				if !policy.forbids_stale() {
					guard.insert(
						(key, locale),
						Arc::new(CachedEntry {
							entry: *entry,
							fetched_at_ms: self.now_ms(),
							policy,
						}),
					);
					changed = true;
				}
			}
			InvalidationEvent::EntryRemoved { key, locale } => {
				let mut guard = self.l0.write().expect("l0 write lock");
				changed = guard.remove(&(key, locale)).is_some();
			}
			InvalidationEvent::TagPurged { tag } => {
				let mut guard = self.l0.write().expect("l0 write lock");
				let before = guard.len();
				guard.retain(|_, cached| !cached.entry.cache_tags.contains(&tag));
				changed = guard.len() != before;
			}
		}
		if changed {
			let _ = self.persist_to_l1();
		}
	}

	/// Spawns a background listener subscribed to origin push invalidations.
	/// Returns `None` if the origin does not support push invalidations or no
	/// Tokio runtime is active.
	pub fn spawn_invalidation_listener(&self) -> Option<tokio::task::JoinHandle<()>> {
		let mut rx = self.origin.subscribe_invalidations()?;
		let handle = tokio::runtime::Handle::try_current().ok()?;
		let client = self.clone();
		Some(handle.spawn(async move {
			while let Ok(event) = rx.recv().await {
				client.apply_invalidation(event);
			}
		}))
	}

	/// Returns the current number of cached entries in L0.
	#[must_use]
	pub fn l0_len(&self) -> usize {
		self.l0.read().expect("l0 read lock").len()
	}
}
