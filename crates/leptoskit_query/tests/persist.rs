#![cfg(not(target_arch = "wasm32"))]

//! Compressed persistent read cache (`LKW v1 + LZ4`) and metered network hint tests.

mod common;

use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering;
use std::time::Duration;

use common::Boom;
use common::Counter;
use common::Gates;
use common::owned;
use common::quiet_client;
use common::settle;
use common::wait_for;
use futures::channel::oneshot;
use futures::lock::Mutex as AsyncMutex;
use leptoskit_query::*;
use leptoskit_reactive::prelude::*;
use parking_lot::Mutex;
use serde::Deserialize;
use serde::Serialize;

static FOCUS_TEST_LOCK: AsyncMutex<()> = AsyncMutex::new(());

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Record {
	id: u64,
	category: String,
	title: String,
	summary: String,
	score: i64,
	active: bool,
}

fn named_scope(name: &'static str, calls: Counter) -> QueryScope<u32, u32, Boom> {
	QueryScope::new(move |key: u32| {
		let calls = calls.clone();
		async move {
			calls.hit();
			Ok(key * 10)
		}
	})
	.with_name(name)
	.with_stale_time(Duration::from_hours(1))
	.with_ssr()
}

fn record_scope(name: &'static str) -> QueryScope<u64, Vec<Record>, Boom> {
	QueryScope::new(|_key: u64| async move { Ok(Vec::new()) })
		.with_name(name)
		.with_stale_time(Duration::from_hours(1))
		.with_ssr()
}

#[tokio::test]
async fn encode_and_decode_snapshot_round_trip_with_lkw_lz4_compression() {
	let client = quiet_client();
	let scope = record_scope("records");
	let base_time = 1_700_000_000_000_u64;

	for page in 0..8_u64 {
		let records: Vec<Record> = (0..40_u64)
			.map(|idx| Record {
				id: page * 100 + idx,
				category: format!("category-{}", idx % 4),
				title: format!("Quarterly report item #{}", page * 100 + idx),
				summary: "Structured offline-first record payload repeated across rows for \
				          columnar and LZ4 compression efficiency."
					.to_owned(),
				score: (idx as i64) * 25 + 1000,
				active: idx % 3 != 0,
			})
			.collect();
		client.set_query_data_at(&scope, page, records, base_time + page * 1_000);
	}

	let state = client.dehydrate_persistable(&QueryFilter::all());
	assert_eq!(state.queries.len(), 8);

	let json_bytes = serde_json::to_vec(&state).expect("serializes to JSON");
	let wire_bytes = encode_snapshot(
		&state,
		"schema-v1",
		base_time + 10_000,
		DEFAULT_MAX_PERSIST_BYTES,
	)
	.expect("encodes LKW v1 + LZ4 snapshot");

	// Columnar LKW v1 + LZ4 should dramatically beat raw JSON (well over 4x smaller).
	assert!(
		wire_bytes.len() * 4 < json_bytes.len(),
		"expected dramatic compression vs JSON: wire={} bytes, json={} bytes",
		wire_bytes.len(),
		json_bytes.len()
	);

	let decoded = decode_snapshot(
		&wire_bytes,
		"schema-v1",
		Duration::from_hours(24),
		base_time + 20_000,
	)
	.expect("decodes snapshot");
	assert_eq!(decoded.queries.len(), 8);

	let restored = quiet_client();
	restored.hydrate_with_gc_time(decoded, GcTime::Never);
	for page in 0..8_u64 {
		assert_eq!(
			restored.get_query_data(&scope, &page),
			client.get_query_data(&scope, &page),
			"page {page} round-tripped losslessly"
		);
	}
}

#[tokio::test]
async fn buster_mismatch_corrupt_bytes_and_max_age_expiry() {
	let client = quiet_client();
	let scope = named_scope("aged", Counter::new());
	let now = 2_000_000_000_000_u64;

	// One old entry (2h old) and one fresh entry (5m old).
	client.set_query_data_at(&scope, 1, 100, now - 7_200_000);
	client.set_query_data_at(&scope, 2, 200, now - 300_000);

	let state = client.dehydrate_persistable(&QueryFilter::all());
	let bytes = encode_snapshot(&state, "v2", now - 60_000, DEFAULT_MAX_PERSIST_BYTES)
		.expect("encodes snapshot");

	// Corrupt bytes return None.
	assert!(
		decode_snapshot(
			&bytes[..bytes.len() / 2],
			"v2",
			Duration::from_hours(24),
			now
		)
		.is_none()
	);
	assert!(decode_snapshot(b"garbage", "v2", Duration::from_hours(24), now).is_none());

	// Buster mismatch discards stale schema cleanly.
	assert!(decode_snapshot(&bytes, "v3", Duration::from_hours(24), now).is_none());

	// Entire snapshot expired (`saved_at` older than max_age) returns None.
	assert!(decode_snapshot(&bytes, "v2", Duration::from_secs(30), now).is_none());

	// Per-entry max_age drops the 2h-old entry while keeping the 5m-old entry.
	let filtered =
		decode_snapshot(&bytes, "v2", Duration::from_hours(1), now).expect("decodes fresh subset");
	assert_eq!(filtered.queries.len(), 1);
	assert_eq!(filtered.queries[0].key_hash, hash_key(&2_u32));
	assert_eq!(filtered.queries[0].data, serde_json::json!(200));
}

#[tokio::test]
async fn max_bytes_evicts_oldest_entries_first() {
	let client = quiet_client();
	let scope = QueryScope::<u32, String, Boom>::new(|_| async { Ok(String::new()) })
		.with_name("blobs")
		.with_ssr();

	let base = 1_750_000_000_000_u64;
	// High-entropy non-periodic payloads so LZ4 cannot collapse all 10 entries into a few dozen bytes.
	let alphabet = b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789-_";
	for id in 1..=10_u32 {
		let mut state = u64::from(id).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0xA076_1D64_78BD_642F;
		let payload: String = (0..512)
			.map(|_| {
				state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
				let mut z = state;
				z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
				z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
				z ^= z >> 31;
				alphabet[(z as usize) & 63] as char
			})
			.collect();
		client.set_query_data_at(&scope, id, payload, base + u64::from(id) * 1_000);
	}

	let state = client.dehydrate_persistable(&QueryFilter::all());
	let full = encode_snapshot(&state, "", base + 20_000, DEFAULT_MAX_PERSIST_BYTES)
		.expect("encodes full");

	// Pick a budget strictly smaller than the full snapshot, large enough for a subset.
	let budget = full.len() / 2;
	let capped = encode_snapshot(&state, "", base + 20_000, budget).expect("fits under budget");
	assert!(
		capped.len() <= budget,
		"encoded size {} must not exceed budget {}",
		capped.len(),
		budget
	);

	let decoded = decode_snapshot(&capped, "", Duration::from_hours(24), base + 25_000)
		.expect("decodes capped snapshot");
	assert!(
		!decoded.queries.is_empty() && decoded.queries.len() < 10,
		"expected partial eviction, got {} queries",
		decoded.queries.len()
	);

	// The surviving entries must be the exact newest contiguous suffix (highest timestamps).
	let kept = decoded.queries.len() as u32;
	let expected_min_id = 10 - kept + 1;
	for id in 1..=10_u32 {
		let present = decoded
			.queries
			.iter()
			.any(|query| query.key_hash == hash_key(&id));
		if id >= expected_min_id {
			assert!(present, "newest entry {id} should be retained");
		} else {
			assert!(!present, "oldest entry {id} should be evicted");
		}
	}

	// Budget smaller than even an empty envelope cleanly returns None.
	assert!(encode_snapshot(&state, "", base + 20_000, 1).is_none());
}

#[tokio::test]
async fn unnamed_scopes_are_skipped_without_panicking() {
	let client = quiet_client();
	let named = named_scope("named-scope", Counter::new());
	let unnamed = QueryScope::<u32, u32, Boom>::new(|key| async move { Ok(key) }).with_ssr();
	let no_codec =
		QueryScope::<u32, u32, Boom>::new(|key| async move { Ok(key) }).with_name("no-codec");

	client.set_query_data(&named, 1, 10);
	client.set_query_data(&unnamed, 2, 20);
	client.set_query_data(&no_codec, 3, 30);

	let state = client.dehydrate_persistable(&QueryFilter::all());
	assert_eq!(state.queries.len(), 1);
	assert_eq!(state.queries[0].scope_name, "named-scope");
	assert_eq!(state.queries[0].key_hash, hash_key(&1_u32));
}

#[tokio::test]
async fn unmounted_pending_hydrations_survive_subsequent_writes_and_gc_time() {
	let _lock = FOCUS_TEST_LOCK.lock().await;
	let storage = MemoryCacheStorage::new();
	let scope_a = named_scope("scope-a", Counter::new());
	let scope_b = named_scope("scope-b", Counter::new());

	// Session 1: write two queries and persist them.
	{
		let client1 = quiet_client();
		let handle1 = client1.persist_with(storage.clone(), PersistOptions::default());
		handle1.ready().await;
		client1.set_query_data(&scope_a, 1, 111);
		client1.set_query_data(&scope_b, 2, 222);
		handle1.flush().await;
	}
	assert_eq!(storage.write_count(), 1);

	// Session 2: use an aggressively short default gc_time to verify persisted
	// hydration uses `GcTime::Never` instead of expiring after `waiting_gc_time()`.
	{
		let client2 = quiet_client();
		client2.set_defaults(client2.defaults().with_gc_time(Duration::from_millis(15)));
		let handle2 = client2.persist_with(storage.clone(), PersistOptions::default());
		handle2.ready().await;

		// Neither scope_a nor scope_b is mounted yet.
		assert!(!client2.query_exists(&scope_a, &1));
		assert!(!client2.query_exists(&scope_b, &2));

		// Wait past the 15ms default gc_time — entries must still survive!
		tokio::time::sleep(Duration::from_millis(40)).await;
		assert_eq!(client2.get_query_data(&scope_a, &1), Some(111));
		assert_eq!(client2.get_query_data(&scope_b, &2), Some(222));

		// Write only scope_b(3); unmounted scope_a(1) and scope_b(2) MUST NOT be wiped.
		client2.set_query_data(&scope_b, 3, 333);
		handle2.flush().await;
	}

	// Session 3: cold-start reload must contain all three queries.
	{
		let client3 = quiet_client();
		let handle3 = client3.persist_with(storage.clone(), PersistOptions::default());
		handle3.ready().await;

		assert_eq!(client3.get_query_data(&scope_a, &1), Some(111));
		assert_eq!(client3.get_query_data(&scope_b, &2), Some(222));
		assert_eq!(client3.get_query_data(&scope_b, &3), Some(333));
	}
}

#[tokio::test(start_paused = true)]
async fn echo_suppression_produces_zero_writes_on_startup() {
	let _lock = FOCUS_TEST_LOCK.lock().await;
	let scope_live = named_scope("pre-mounted", Counter::new());
	let scope_lazy = named_scope("lazy-mounted", Counter::new());

	// Prepare a persisted snapshot on disk.
	let seed_client = quiet_client();
	let now = now_ms();
	seed_client.set_query_data_at(&scope_live, 1, 100, now);
	seed_client.set_query_data_at(&scope_lazy, 2, 200, now);
	let snapshot = encode_snapshot(
		&seed_client.dehydrate_persistable(&QueryFilter::all()),
		"v1",
		now,
		DEFAULT_MAX_PERSIST_BYTES,
	)
	.expect("encodes snapshot");

	let storage = MemoryCacheStorage::with_bytes(snapshot);

	// Client already has `scope_live(1)` mounted with older data before persistence attaches,
	// so startup hydration emits `CacheEvent::Updated` on it — echo suppression must ignore it!
	let client = quiet_client();
	client.set_query_data_at(&scope_live, 1, 50, now - 5_000);

	let handle = client.persist_with(
		storage.clone(),
		PersistOptions::new()
			.with_buster("v1")
			.with_debounce(Duration::from_secs(1)),
	);
	handle.ready().await;

	assert_eq!(client.get_query_data(&scope_live, &1), Some(100));
	assert_eq!(client.get_query_data(&scope_lazy, &2), Some(200));

	// Even mounting the lazily hydrated query from `pending_hydration` must not echo a write.
	let (owner, lazy_handle) = owned(|| {
		use_query_in(
			client.clone(),
			scope_lazy.clone(),
			|| 2,
			QueryObserverOptions::new().with_enabled(|| false),
		)
	});
	assert_eq!(lazy_handle.data(), Some(200));

	// Advance well past the debounce window.
	tokio::time::sleep(Duration::from_secs(10)).await;
	settle().await;
	assert_eq!(
		storage.write_count(),
		0,
		"startup hydration and cold-start mount must perform 0 disk writes"
	);

	owner.cleanup();
	drop(handle);
}

#[tokio::test(start_paused = true)]
async fn streaming_updates_for_60s_produce_zero_writes_until_settled() {
	let _lock = FOCUS_TEST_LOCK.lock().await;
	let client = quiet_client();
	let storage = MemoryCacheStorage::new();
	let scope = named_scope("stream", Counter::new());

	let handle = client.persist_with(
		storage.clone(),
		PersistOptions::new().with_debounce(Duration::from_secs(1)),
	);
	handle.ready().await;

	// Stream updates every 200ms for 60 virtual seconds (300 updates).
	for tick in 1..=300_u32 {
		client.set_query_data(&scope, 1, tick);
		tokio::time::sleep(Duration::from_millis(200)).await;
		assert_eq!(
			storage.write_count(),
			0,
			"expected 0 writes while actively streaming (tick {tick})"
		);
	}

	// Still 0 writes 950ms after the final update (200ms in loop + 750ms < 1s).
	tokio::time::sleep(Duration::from_millis(750)).await;
	assert_eq!(storage.write_count(), 0);

	// Once the 1s debounce settles, exactly 1 write occurs containing the latest value (300).
	tokio::time::sleep(Duration::from_millis(100)).await;
	settle().await;
	assert_eq!(
		storage.write_count(),
		1,
		"expected exactly 1 write after stream settled"
	);

	let saved = storage.bytes().expect("snapshot written");
	let decoded = decode_snapshot(&saved, "", Duration::from_hours(24), now_ms()).expect("decodes");
	assert_eq!(decoded.queries.len(), 1);
	assert_eq!(decoded.queries[0].data, serde_json::json!(300));

	drop(handle);
}

#[tokio::test(start_paused = true)]
async fn streaming_updates_flush_promptly_on_blur_and_explicit_flush() {
	let _lock = FOCUS_TEST_LOCK.lock().await;
	FocusManager::set_focused(Some(true));

	let client = quiet_client();
	let storage = MemoryCacheStorage::new();
	let scope = named_scope("blur-stream", Counter::new());

	let handle = client.persist_with(
		storage.clone(),
		PersistOptions::new().with_debounce(Duration::from_secs(5)),
	);
	handle.ready().await;

	// Blurring while clean performs 0 writes.
	FocusManager::set_focused(Some(false));
	settle().await;
	assert_eq!(
		storage.write_count(),
		0,
		"blur on clean cache writes nothing"
	);
	FocusManager::set_focused(Some(true));

	// Rapid updates with a 5s debounce.
	for i in 1..=20_u32 {
		client.set_query_data(&scope, 1, i);
		tokio::time::sleep(Duration::from_millis(100)).await;
	}
	assert_eq!(storage.write_count(), 0);

	// App backgrounds -> blur flushes dirty state immediately without waiting 5s.
	FocusManager::set_focused(Some(false));
	wait_for("blur flushes dirty state", || storage.write_count() == 1).await;

	let decoded = decode_snapshot(
		&storage.bytes().expect("saved"),
		"",
		Duration::from_hours(24),
		now_ms(),
	)
	.expect("decodes");
	assert_eq!(decoded.queries[0].data, serde_json::json!(20));

	// Letting the original 5s debounce window pass must NOT write a duplicate snapshot.
	tokio::time::sleep(Duration::from_secs(10)).await;
	settle().await;
	assert_eq!(storage.write_count(), 1);

	// Explicit flush also writes immediately and cancels any pending debounce.
	client.set_query_data(&scope, 1, 99);
	assert_eq!(storage.write_count(), 1);
	handle.flush().await;
	assert_eq!(storage.write_count(), 2);

	tokio::time::sleep(Duration::from_secs(10)).await;
	settle().await;
	assert_eq!(storage.write_count(), 2);

	FocusManager::set_focused(None);
	drop(handle);
}

#[tokio::test(start_paused = true)]
async fn added_without_data_does_not_write_and_drop_stops_persistence() {
	let _lock = FOCUS_TEST_LOCK.lock().await;
	let client = quiet_client();
	let storage = MemoryCacheStorage::new();
	let gates = Gates::new();
	let scope = gates.scope("pending-only").with_ssr();

	let handle = client.persist_with(
		storage.clone(),
		PersistOptions::new().with_debounce(Duration::from_millis(200)),
	);
	handle.ready().await;

	// Start a fetch that stays pending (`CacheEvent::Added`, no data yet).
	let (owner, _q) = owned(|| {
		use_query_in(
			client.clone(),
			scope.clone(),
			|| 1,
			QueryObserverOptions::new(),
		)
	});
	tokio::time::sleep(Duration::from_secs(2)).await;
	settle().await;
	assert_eq!(
		storage.write_count(),
		0,
		"CacheEvent::Added without data must not trigger a write"
	);

	// Settle the fetch -> schedules debounced write -> drop handle before debounce elapses.
	gates.answer(0, Ok(42));
	wait_for("query settled", || {
		client.get_query_data(&scope, &1) == Some(42)
	})
	.await;
	drop(handle);

	tokio::time::sleep(Duration::from_secs(2)).await;
	settle().await;
	assert_eq!(
		storage.write_count(),
		0,
		"dropping PersistHandle cancels pending debounced writes"
	);

	// Subsequent mutations after drop also trigger 0 writes.
	client.set_query_data(&scope, 1, 77);
	tokio::time::sleep(Duration::from_secs(2)).await;
	settle().await;
	assert_eq!(storage.write_count(), 0);

	owner.cleanup();
}

#[tokio::test(start_paused = true)]
async fn max_age_drops_stale_entries_on_encode_and_removed_updates_storage() {
	let _lock = FOCUS_TEST_LOCK.lock().await;
	let client = quiet_client();
	let storage = MemoryCacheStorage::new();
	let scope = named_scope("expiry-encode", Counter::new());

	let handle = client.persist_with(
		storage.clone(),
		PersistOptions::new()
			.with_max_age(Duration::from_secs(60))
			.with_debounce(Duration::from_millis(200)),
	);
	handle.ready().await;

	let now = now_ms();
	client.set_query_data_at(&scope, 1, 10, now - 120_000); // older than 60s max_age
	client.set_query_data_at(&scope, 2, 20, now); // fresh
	handle.flush().await;

	let decoded = decode_snapshot(
		&storage.bytes().expect("saved"),
		"",
		Duration::from_secs(60),
		now_ms(),
	)
	.expect("decodes");
	assert_eq!(decoded.queries.len(), 1);
	assert_eq!(decoded.queries[0].key_hash, hash_key(&2_u32));

	// Removing key 2 emits `CacheEvent::Removed` and persists the removal after debounce.
	client.remove_queries(QueryFilter::key(&scope, &2));
	tokio::time::sleep(Duration::from_millis(300)).await;
	settle().await;
	assert_eq!(storage.write_count(), 2);

	let after_remove = decode_snapshot(
		&storage.bytes().expect("saved"),
		"",
		Duration::from_secs(60),
		now_ms(),
	)
	.expect("decodes");
	assert!(after_remove.queries.is_empty());

	drop(handle);
}

/// Storage whose first `load` waits on a gate so we can verify writes arriving
/// before cold-start hydration completes do not clobber unmounted disk entries.
struct GatedLoadStorage {
	inner: MemoryCacheStorage,
	load_gate: Mutex<Option<oneshot::Receiver<()>>>,
}

impl CacheStorage for GatedLoadStorage {
	fn load(&self) -> BoxFuture<'static, Option<Vec<u8>>> {
		let rx = self.load_gate.lock().take();
		let inner = self.inner.clone();
		Box::pin(async move {
			if let Some(rx) = rx {
				let _ = rx.await;
			}
			inner.bytes()
		})
	}

	fn save(&self, bytes: Vec<u8>) -> BoxFuture<'static, ()> {
		self.inner.save(bytes)
	}

	fn remove(&self) -> BoxFuture<'static, ()> {
		self.inner.remove()
	}
}

#[tokio::test(start_paused = true)]
async fn writes_before_initial_load_completes_wait_and_merge_with_disk() {
	let _lock = FOCUS_TEST_LOCK.lock().await;
	let scope_disk = named_scope("from-disk", Counter::new());
	let scope_local = named_scope("from-local", Counter::new());

	let seed = quiet_client();
	let now = now_ms();
	seed.set_query_data_at(&scope_disk, 1, 100, now);
	let initial_bytes = encode_snapshot(
		&seed.dehydrate_persistable(&QueryFilter::all()),
		"",
		now,
		DEFAULT_MAX_PERSIST_BYTES,
	)
	.expect("encodes");

	let backing = MemoryCacheStorage::with_bytes(initial_bytes);
	let (tx, rx) = oneshot::channel();
	let gated = GatedLoadStorage {
		inner: backing.clone(),
		load_gate: Mutex::new(Some(rx)),
	};

	let client = quiet_client();
	let handle = client.persist_with(
		gated,
		PersistOptions::new().with_debounce(Duration::from_millis(100)),
	);

	// Write locally BEFORE disk load has completed, and advance past debounce.
	client.set_query_data(&scope_local, 2, 200);
	tokio::time::sleep(Duration::from_secs(1)).await;
	assert_eq!(
		backing.write_count(),
		0,
		"debounced save must wait for initial cold-start load"
	);

	// Now let disk load complete.
	tx.send(()).expect("releases load");
	handle.ready().await;
	wait_for("merged snapshot written", || backing.write_count() == 1).await;

	let decoded = decode_snapshot(
		&backing.bytes().expect("saved"),
		"",
		Duration::from_hours(24),
		now_ms(),
	)
	.expect("decodes");
	assert_eq!(decoded.queries.len(), 2);

	let fresh_client = quiet_client();
	fresh_client.hydrate_with_gc_time(decoded, GcTime::Never);
	assert_eq!(fresh_client.get_query_data(&scope_disk, &1), Some(100));
	assert_eq!(fresh_client.get_query_data(&scope_local, &2), Some(200));

	drop(handle);
}

/// Storage whose first save pauses on a gate, verifying that serialized saves
/// never allow an older save to overwrite a newer write.
struct SlowFirstSaveStorage {
	inner: MemoryCacheStorage,
	first_save_started: Arc<AtomicBool>,
	first_save_gate: Arc<Mutex<Option<oneshot::Receiver<()>>>>,
	calls: Arc<AtomicUsize>,
}

impl CacheStorage for SlowFirstSaveStorage {
	fn load(&self) -> BoxFuture<'static, Option<Vec<u8>>> {
		self.inner.load()
	}

	fn save(&self, bytes: Vec<u8>) -> BoxFuture<'static, ()> {
		let call = self.calls.fetch_add(1, Ordering::SeqCst);
		let inner = self.inner.clone();
		let started = Arc::clone(&self.first_save_started);
		let gate = if call == 0 {
			self.first_save_gate.lock().take()
		} else {
			None
		};
		Box::pin(async move {
			if let Some(rx) = gate {
				started.store(true, Ordering::SeqCst);
				let _ = rx.await;
			}
			inner.save(bytes).await;
		})
	}

	fn remove(&self) -> BoxFuture<'static, ()> {
		self.inner.remove()
	}
}

#[tokio::test(start_paused = true)]
async fn older_async_save_never_overwrites_newer_state() {
	let _lock = FOCUS_TEST_LOCK.lock().await;
	let backing = MemoryCacheStorage::new();
	let started = Arc::new(AtomicBool::new(false));
	let (release_tx, release_rx) = oneshot::channel();
	let storage = SlowFirstSaveStorage {
		inner: backing.clone(),
		first_save_started: Arc::clone(&started),
		first_save_gate: Arc::new(Mutex::new(Some(release_rx))),
		calls: Arc::new(AtomicUsize::new(0)),
	};

	let client = quiet_client();
	let scope = named_scope("ordered-save", Counter::new());
	let handle = client.persist_with(
		storage,
		PersistOptions::new().with_debounce(Duration::from_millis(100)),
	);
	handle.ready().await;

	// First write begins saving and stalls inside `storage.save`.
	client.set_query_data(&scope, 1, 1);
	tokio::time::sleep(Duration::from_millis(150)).await;
	wait_for("first save in flight", || started.load(Ordering::SeqCst)).await;

	// While save #1 is in flight, update to value 2 and let its debounce elapse.
	client.set_query_data(&scope, 1, 2);
	tokio::time::sleep(Duration::from_millis(150)).await;

	// Release save #1; save #2 runs strictly after save #1 so disk ends with value 2.
	release_tx.send(()).expect("releases save 1");
	wait_for("both saves finished", || backing.write_count() == 2).await;

	let decoded = decode_snapshot(
		&backing.bytes().expect("saved"),
		"",
		Duration::from_hours(24),
		now_ms(),
	)
	.expect("decodes");
	assert_eq!(decoded.queries[0].data, serde_json::json!(2));

	drop(handle);
}

#[test]
fn online_manager_metered_state_defaults_false_and_updates_reactively() {
	common::init();

	assert!(!OnlineManager::is_metered_untracked());
	assert!(!OnlineManager::is_metered());

	let (owner, memo) = owned(|| Memo::new(|_| OnlineManager::is_metered()));
	assert!(!memo.get_untracked());

	OnlineManager::set_metered(true);
	assert!(OnlineManager::is_metered_untracked());
	assert!(OnlineManager::is_metered());
	assert!(memo.get_untracked());

	OnlineManager::set_metered(false);
	assert!(!OnlineManager::is_metered_untracked());
	assert!(!memo.get_untracked());

	owner.cleanup();
}

#[tokio::test(start_paused = true)]
async fn unchanged_snapshots_skip_redundant_storage_writes() {
	let _lock = FOCUS_TEST_LOCK.lock().await;
	let client = quiet_client();
	let storage = MemoryCacheStorage::new();
	let scope = named_scope("dedupe-persist", Counter::new());
	let unnamed = QueryScope::<u32, u32, Boom>::new(|key| async move { Ok(key) }).with_ssr();

	let handle = client.persist_with(
		storage.clone(),
		PersistOptions::new().with_debounce(Duration::from_millis(100)),
	);
	handle.ready().await;

	let t0 = now_ms();
	client.set_query_data_at(&scope, 1, 100, t0);
	tokio::time::sleep(Duration::from_millis(200)).await;
	settle().await;
	assert_eq!(storage.write_count(), 1);

	// Re-writing identical data + timestamp ticks `data_update_count` without
	// changing persisted content -> must not write again.
	client.set_query_data_at(&scope, 1, 100, t0);
	tokio::time::sleep(Duration::from_millis(200)).await;
	settle().await;
	assert_eq!(
		storage.write_count(),
		1,
		"identical persisted state must not trigger a redundant disk write"
	);

	// Removing an unpersisted (unnamed) query emits `CacheEvent::Removed`
	// without changing persisted queries -> must not write again.
	client.set_query_data(&unnamed, 9, 900);
	client.remove_queries(QueryFilter::key(&unnamed, &9));
	tokio::time::sleep(Duration::from_millis(200)).await;
	settle().await;
	assert_eq!(
		storage.write_count(),
		1,
		"removing an unpersisted query must not trigger a redundant disk write"
	);

	// Explicit flush when nothing changed also skips a redundant write.
	handle.flush().await;
	assert_eq!(storage.write_count(), 1);

	// A genuine data change writes to storage as expected.
	client.set_query_data_at(&scope, 1, 200, t0 + 1_000);
	handle.flush().await;
	assert_eq!(storage.write_count(), 2);

	let decoded = decode_snapshot(
		&storage.bytes().expect("saved"),
		"",
		Duration::from_hours(24),
		now_ms(),
	)
	.expect("decodes");
	assert_eq!(decoded.queries.len(), 1);
	assert_eq!(decoded.queries[0].data, serde_json::json!(200));

	drop(handle);
}
