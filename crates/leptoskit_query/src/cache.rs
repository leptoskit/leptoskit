//! The query cache: the map behind every [`QueryClient`](crate::QueryClient).

use std::collections::BTreeSet;
use std::collections::HashMap;
use std::sync::Arc;

use leptoskit_reactive::prelude::*;
use parking_lot::Mutex;
use parking_lot::RwLock;

use crate::filters::QueryFilter;
use crate::hydration::DehydratedQuery;
use crate::key::ScopeId;
use crate::listeners::Listeners;
use crate::listeners::Subscription;
use crate::options::GcTime;
use crate::query::AnyQuery;
use crate::query::QueryInfo;
use crate::signal::ReactiveCell;
use crate::time::millis;
use crate::time::now_ms;

/// What changed in the cache.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CacheEvent {
	/// A query was created.
	Added,
	/// A query was garbage collected or removed.
	Removed,
	/// A query's data, error, or status changed.
	Updated,
	/// An observer mounted.
	ObserverAdded,
	/// An observer unmounted.
	ObserverRemoved,
}

/// A cache event and the query it concerns.
#[derive(Clone, Debug)]
pub struct CacheNotification {
	/// What happened.
	pub event: CacheEvent,
	/// The query it happened to.
	pub query: QueryInfo,
}

/// Every query of one scope whose key has one hash: almost always a single
/// query, more only when distinct keys collide.
type Bucket = Vec<Arc<dyn AnyQuery>>;

pub(crate) struct CacheInner {
	queries: RwLock<HashMap<(ScopeId, u64), Bucket>>,
	/// How many queries are fetching right now (exposed through
	/// [`QueryClient::fetching_count_signal`](crate::QueryClient::fetching_count_signal)).
	pub(crate) fetching: ArcRwSignal<usize>,
	/// Thread-safe mirror for
	/// [`QueryClient::fetching_count`](crate::QueryClient::fetching_count)
	/// and [`use_is_fetching`](crate::use_is_fetching).
	pub(crate) fetching_count: ReactiveCell<usize>,
	/// Notified whenever a query is added or removed.
	pub(crate) version: ArcTrigger,
	listeners: Listeners<CacheNotification>,
	/// Dehydrated data waiting for its query to be created.
	pending_hydration: Mutex<PendingHydrations>,
}

impl CacheInner {
	pub(crate) fn new() -> Arc<Self> {
		Arc::new(Self {
			queries: RwLock::new(HashMap::new()),
			fetching: ArcRwSignal::new(0),
			fetching_count: ReactiveCell::new(0),
			version: ArcTrigger::new(),
			listeners: Listeners::default(),
			pending_hydration: Mutex::new(PendingHydrations::default()),
		})
	}

	pub(crate) fn increment_fetching(&self) {
		self.fetching_count.maybe_update(|count| {
			*count += 1;
			true
		});
		self.fetching.update(|count| *count += 1);
	}

	pub(crate) fn decrement_fetching(&self) {
		self.fetching_count.maybe_update(|count| {
			let next = count.saturating_sub(1);
			let changed = next != *count;
			*count = next;
			changed
		});
		self.fetching
			.update(|count| *count = count.saturating_sub(1));
	}

	/// The query whose key hashes to `key_hash` and satisfies `is_key`.
	pub(crate) fn get(
		&self,
		scope: ScopeId,
		key_hash: u64,
		is_key: impl Fn(&Arc<dyn AnyQuery>) -> bool,
	) -> Option<Arc<dyn AnyQuery>> {
		let queries = self.queries.read();
		let bucket = queries.get(&(scope, key_hash))?;
		bucket.iter().find(|query| is_key(query)).cloned()
	}

	/// The query for a scope and key hash when exactly one key has that hash.
	///
	/// Dehydrated data names its query by scope and key hash alone, so where
	/// keys collide nothing crosses a process boundary: the queries fetch for
	/// themselves rather than risk taking each other's data.
	pub(crate) fn unique(&self, scope: ScopeId, key_hash: u64) -> Option<Arc<dyn AnyQuery>> {
		match self.queries.read().get(&(scope, key_hash))?.as_slice() {
			[query] => Some(Arc::clone(query)),
			_ => None,
		}
	}

	/// Returns the query for which `is_key` holds, creating it with `create`
	/// when absent.
	///
	/// A freshly created query receives any data hydrated for it earlier, and
	/// is collected after its gc time unless something observes it first.
	pub(crate) fn get_or_insert_with(
		&self,
		scope: ScopeId,
		key_hash: u64,
		is_key: impl Fn(&Arc<dyn AnyQuery>) -> bool,
		create: impl FnOnce() -> Arc<dyn AnyQuery>,
	) -> Arc<dyn AnyQuery> {
		if let Some(query) = self.get(scope, key_hash, &is_key) {
			return query;
		}

		let (query, alone) = {
			let mut queries = self.queries.write();
			let bucket = queries.entry((scope, key_hash)).or_default();
			if let Some(query) = bucket.iter().find(|query| is_key(query)) {
				return Arc::clone(query);
			}

			let query = create();
			bucket.push(Arc::clone(&query));
			(query, bucket.len() == 1)
		};
		let waiting = self.pending_hydration.lock().take((scope, key_hash));

		if let Some(waiting) = waiting.filter(|waiting| alone && !waiting.is_expired(now_ms())) {
			query.seed_hydrated(&waiting.query);
		}

		query.schedule_gc();
		self.emit(CacheEvent::Added, &*query);
		self.version.notify();
		query
	}

	/// Removes exactly `query`, if it is still cached.
	///
	/// By identity rather than by key: a timer or task that outlived the query
	/// it was started for must not evict the query that replaced it.
	pub(crate) fn remove(&self, query: &Arc<dyn AnyQuery>) {
		let id = (query.scope_id(), query.key_hash());
		let removed = {
			let mut queries = self.queries.write();
			let Some(bucket) = queries.get_mut(&id) else {
				return;
			};
			let Some(index) = bucket.iter().position(|cached| Arc::ptr_eq(cached, query)) else {
				return;
			};
			let removed = bucket.remove(index);
			if bucket.is_empty() {
				queries.remove(&id);
			}

			removed
		};
		removed.cancel();
		removed.on_removed();
		self.emit(CacheEvent::Removed, &*removed);

		self.version.notify();
	}

	pub(crate) fn all(&self) -> Vec<Arc<dyn AnyQuery>> {
		self.queries.read().values().flatten().cloned().collect()
	}

	pub(crate) fn find_all(&self, filter: &QueryFilter) -> Vec<Arc<dyn AnyQuery>> {
		let candidates: Vec<Arc<dyn AnyQuery>> = {
			let queries = self.queries.read();
			match (filter.scope, filter.key_hash) {
				(Some(scope), Some(key_hash)) => {
					queries.get(&(scope, key_hash)).cloned().unwrap_or_default()
				}
				(Some(scope), None) => queries
					.iter()
					.filter(|((entry_scope, _), _)| *entry_scope == scope)
					.flat_map(|(_, bucket)| bucket.iter().cloned())
					.collect(),
				(None, Some(key_hash)) => queries
					.iter()
					.filter(|((_, entry_hash), _)| *entry_hash == key_hash)
					.flat_map(|(_, bucket)| bucket.iter().cloned())
					.collect(),
				(None, None) => queries.values().flatten().cloned().collect(),
			}
		};

		candidates
			.into_iter()
			.filter(|query| filter.matches(query))
			.collect()
	}

	pub(crate) fn clear(&self) {
		let queries: Vec<_> = self
			.queries
			.write()
			.drain()
			.flat_map(|(_, bucket)| bucket)
			.collect();

		for query in &queries {
			query.cancel();
			query.on_removed();
			self.emit(CacheEvent::Removed, &**query);
		}

		self.pending_hydration.lock().clear();

		if !queries.is_empty() {
			self.version.notify();
		}
	}

	pub(crate) fn subscribe(
		&self,
		listener: impl Fn(&CacheNotification) + Send + Sync + 'static,
	) -> Subscription {
		self.listeners.subscribe(listener)
	}

	pub(crate) fn emit(&self, event: CacheEvent, query: &dyn AnyQuery) {
		if self.listeners.is_empty() {
			return;
		}

		self.listeners.emit(&CacheNotification {
			event,
			query: query.info(),
		});
	}

	pub(crate) fn on_focus(&self) {
		for query in self.all() {
			query.on_focus();
		}
	}

	pub(crate) fn on_online(&self) {
		for query in self.all() {
			query.on_online();
		}
	}

	/// Data hydrated for a query that has not been created yet.
	pub(crate) fn pending_hydration(
		&self,
		scope: ScopeId,
		key_hash: u64,
	) -> Option<DehydratedQuery> {
		self.pending_hydration
			.lock()
			.get_unexpired((scope, key_hash), now_ms())
			.cloned()
	}

	/// All unexpired dehydrated entries still waiting for their queries to be
	/// created.
	pub(crate) fn pending_hydrations(&self) -> Vec<DehydratedQuery> {
		self.pending_hydration.lock().all_unexpired(now_ms())
	}

	/// Hydrates a query now if it exists, or when it is created.
	///
	/// Waiting data is dropped once `gc_time` passes without its query being
	/// created, as an unobserved query would be. Without that, a tab synced
	/// with busier peers would keep every write it never reads.
	pub(crate) fn hydrate(&self, dehydrated: DehydratedQuery, gc_time: GcTime) {
		let id = (dehydrated.scope, dehydrated.key_hash);
		let cached = self.queries.read().get(&id).cloned();

		if let Some(bucket) = cached {
			// Colliding keys cannot tell whose data this is; see `unique`.
			if let [query] = bucket.as_slice() {
				query.hydrate(&dehydrated);
			}

			return;
		}

		let now = now_ms();
		let expires_at = match gc_time {
			GcTime::Duration(gc_time) => Some(now.saturating_add(millis(gc_time))),
			GcTime::Never => None,
		};

		let mut pending = self.pending_hydration.lock();
		pending.evict_expired(now);
		pending.insert_if_newer(dehydrated, expires_at, now);
	}

	/// Hydrates a batch of queries, checking live entries and evicting expired
	/// pending entries once instead of scanning on every item.
	pub(crate) fn hydrate_many(&self, queries: Vec<DehydratedQuery>, gc_time: GcTime) {
		if queries.is_empty() {
			return;
		}

		let now = now_ms();
		let expires_at = match gc_time {
			GcTime::Duration(gc_time) => Some(now.saturating_add(millis(gc_time))),
			GcTime::Never => None,
		};

		let mut live_to_hydrate: Vec<(Arc<dyn AnyQuery>, DehydratedQuery)> = Vec::new();
		let mut to_pend: Vec<DehydratedQuery> = Vec::new();

		{
			let cached = self.queries.read();
			for dehydrated in queries {
				let id = (dehydrated.scope, dehydrated.key_hash);
				if let Some(bucket) = cached.get(&id) {
					// Colliding keys cannot tell whose data this is; see `unique`.
					if let [query] = bucket.as_slice() {
						live_to_hydrate.push((Arc::clone(query), dehydrated));
					}
				} else {
					to_pend.push(dehydrated);
				}
			}
		}

		if !to_pend.is_empty() {
			let mut pending = self.pending_hydration.lock();
			pending.evict_expired(now);
			pending.entries.reserve(to_pend.len());
			for dehydrated in to_pend {
				pending.insert_if_newer(dehydrated, expires_at, now);
			}
		}

		for (query, dehydrated) in live_to_hydrate {
			query.hydrate(&dehydrated);
		}
	}
}

/// Dehydrated entries waiting for their queries, indexed by key for `O(1)`
/// lookup and by expiry timestamp so expired entries are evicted without
/// scanning the full map.
#[derive(Default)]
struct PendingHydrations {
	entries: HashMap<(ScopeId, u64), Waiting>,
	expiries: BTreeSet<(u64, (ScopeId, u64))>,
}

impl PendingHydrations {
	fn get_unexpired(&self, id: (ScopeId, u64), now: u64) -> Option<&DehydratedQuery> {
		self.entries
			.get(&id)
			.filter(|waiting| !waiting.is_expired(now))
			.map(|waiting| &waiting.query)
	}

	fn take(&mut self, id: (ScopeId, u64)) -> Option<Waiting> {
		let waiting = self.entries.remove(&id)?;
		if let Some(expires_at) = waiting.expires_at {
			self.expiries.remove(&(expires_at, id));
		}
		Some(waiting)
	}

	fn evict_expired(&mut self, now: u64) {
		while let Some(&(expires_at, id)) = self.expiries.first() {
			if now < expires_at {
				break;
			}
			self.expiries.pop_first();
			self.entries.remove(&id);
		}
	}

	fn insert_if_newer(&mut self, dehydrated: DehydratedQuery, expires_at: Option<u64>, now: u64) {
		let id = (dehydrated.scope, dehydrated.key_hash);
		// Older data never replaces newer, matching `Query::hydrate`.
		if let Some(existing) = self.entries.get(&id) {
			if !existing.is_expired(now)
				&& existing.query.data_updated_at >= dehydrated.data_updated_at
			{
				return;
			}
			if let Some(old_expiry) = existing.expires_at {
				self.expiries.remove(&(old_expiry, id));
			}
		}

		if let Some(expiry) = expires_at {
			self.expiries.insert((expiry, id));
		}

		self.entries.insert(
			id,
			Waiting {
				query: dehydrated,
				expires_at,
			},
		);
	}

	fn all_unexpired(&mut self, now: u64) -> Vec<DehydratedQuery> {
		self.evict_expired(now);
		self.entries
			.values()
			.map(|waiting| waiting.query.clone())
			.collect()
	}

	fn clear(&mut self) {
		self.entries.clear();
		self.expiries.clear();
	}
}

/// Dehydrated data waiting for its query, and when to stop waiting.
struct Waiting {
	query: DehydratedQuery,
	expires_at: Option<u64>,
}

impl Waiting {
	fn is_expired(&self, now: u64) -> bool {
		self.expires_at.is_some_and(|expires_at| now >= expires_at)
	}
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
	use std::hash::Hash;
	use std::hash::Hasher;
	use std::time::Duration;

	use crate::DehydratedQuery;
	use crate::DehydratedState;
	use crate::GcTime;
	use crate::QueryClient;
	use crate::QueryDefaults;
	use crate::QueryFilter;
	use crate::QueryScope;
	use crate::hash_key;
	use crate::time::now_ms;

	#[derive(Clone, Debug, PartialEq, Eq)]
	struct CollidingKey(u32);

	impl Hash for CollidingKey {
		fn hash<H: Hasher>(&self, state: &mut H) {
			state.write_u8(0);
		}
	}

	fn dehydrated_u32(
		scope: &QueryScope<u32, u32, String>,
		key: u32,
		value: u32,
		updated_at: u64,
	) -> DehydratedQuery {
		DehydratedQuery {
			scope: scope.id(),
			scope_name: scope.name().to_owned(),
			key: format!("{key}"),
			key_hash: hash_key(&key),
			data: serde_json::json!(value),
			data_updated_at: updated_at,
		}
	}

	#[tokio::test]
	async fn find_all_uses_bucket_and_scope_lookups_accurately() {
		leptoskit_reactive::Executor::init_tokio();
		let client =
			QueryClient::new().with_defaults(QueryDefaults::new().with_gc_time(GcTime::Never));
		let scope_a = QueryScope::new(|key: u32| async move { Ok::<u32, String>(key) })
			.with_name("cache-find-a")
			.with_stale_time(Duration::from_secs(60));
		let scope_b = QueryScope::new(|key: u32| async move { Ok::<u32, String>(key * 2) })
			.with_name("cache-find-b")
			.with_stale_time(Duration::from_secs(60));
		let colliding =
			QueryScope::new(|key: CollidingKey| async move { Ok::<u32, String>(key.0) })
				.with_name("cache-find-colliding")
				.with_stale_time(Duration::from_secs(60));

		for key in 0..30_u32 {
			client.set_query_data(&scope_a, key, key);
			client.set_query_data(&scope_b, key, key * 2);
		}
		client.set_query_data(&colliding, CollidingKey(1), 10);
		client.set_query_data(&colliding, CollidingKey(2), 20);

		let cache = client.cache();

		// O(1) bucket hit & miss.
		let single = cache.find_all(&QueryFilter::key(&scope_a, &17));
		assert_eq!(single.len(), 1);
		assert_eq!(single[0].scope_id(), scope_a.id());
		assert_eq!(single[0].key_hash(), hash_key(&17_u32));
		assert!(cache.find_all(&QueryFilter::key(&scope_a, &999)).is_empty());

		// Colliding keys in the same bucket still narrow to the exact key.
		let exact = cache.find_all(&QueryFilter::key(&colliding, &CollidingKey(1)));
		assert_eq!(exact.len(), 1);
		assert_eq!(exact[0].info().key, "CollidingKey(1)");

		// Scope-filtered lookup & secondary filters.
		assert_eq!(cache.find_all(&QueryFilter::scope(&scope_a)).len(), 30);
		assert_eq!(
			cache
				.find_all(&QueryFilter::scope(&scope_a).stale(false))
				.len(),
			30
		);
		assert!(
			cache
				.find_all(&QueryFilter::scope(&scope_a).stale(true))
				.is_empty()
		);
		assert_eq!(cache.find_all(&QueryFilter::all()).len(), 62);
	}

	#[tokio::test]
	async fn hydrate_with_gc_time_handles_large_batch() {
		leptoskit_reactive::Executor::init_tokio();
		let client =
			QueryClient::new().with_defaults(QueryDefaults::new().with_gc_time(GcTime::Never));
		let alpha = QueryScope::new(|key: u32| async move { Ok::<u32, String>(key) })
			.with_name("hydrate-alpha")
			.with_stale_time(Duration::from_secs(60))
			.with_ssr();
		let beta = QueryScope::new(|key: u32| async move { Ok::<u32, String>(key) })
			.with_name("hydrate-beta")
			.with_stale_time(Duration::from_secs(60))
			.with_ssr();

		let base_ts = now_ms();
		for key in 0..5_u32 {
			client.set_query_data_at(&alpha, key, 1, base_ts - 5_000);
		}
		for key in 5..10_u32 {
			client.set_query_data_at(&alpha, key, 9_999, base_ts + 5_000);
		}

		let queries: Vec<DehydratedQuery> = (0..150_u32)
			.map(|key| dehydrated_u32(&alpha, key, key + 1_000, base_ts))
			.chain((0..100_u32).map(|key| dehydrated_u32(&beta, key, key + 2_000, base_ts)))
			.collect();

		client.hydrate_with_gc_time(DehydratedState { queries }, GcTime::Never);

		for key in 0..5_u32 {
			assert_eq!(client.get_query_data(&alpha, &key), Some(key + 1_000));
		}
		for key in 5..10_u32 {
			assert_eq!(client.get_query_data(&alpha, &key), Some(9_999));
		}
		for key in 10..150_u32 {
			assert!(!client.query_exists(&alpha, &key));
			assert_eq!(client.get_query_data(&alpha, &key), Some(key + 1_000));
		}
		for key in 0..100_u32 {
			assert_eq!(client.get_query_data(&beta, &key), Some(key + 2_000));
		}

		assert_eq!(client.fetch_query(&alpha, 149).await, Ok(1_149));
		assert_eq!(client.cache().pending_hydrations().len(), 239);
	}

	#[tokio::test]
	async fn hydrate_with_gc_time_evicts_expired_batch() {
		leptoskit_reactive::Executor::init_tokio();
		let client =
			QueryClient::new().with_defaults(QueryDefaults::new().with_gc_time(GcTime::Never));
		let alpha = QueryScope::new(|key: u32| async move { Ok::<u32, String>(key) })
			.with_name("hydrate-expiring")
			.with_stale_time(Duration::from_secs(60))
			.with_ssr();
		let base_ts = now_ms();

		let queries: Vec<DehydratedQuery> = (0..220_u32)
			.map(|key| dehydrated_u32(&alpha, key, key + 5_000, base_ts))
			.collect();
		client.hydrate_with_gc_time(
			DehydratedState { queries },
			GcTime::Duration(Duration::from_millis(25)),
		);
		assert_eq!(client.get_query_data(&alpha, &0), Some(5_000));
		assert_eq!(client.get_query_data(&alpha, &219), Some(5_219));

		tokio::time::sleep(Duration::from_millis(50)).await;
		assert_eq!(client.get_query_data(&alpha, &0), None);
		assert!(client.cache().pending_hydrations().is_empty());

		client.hydrate_with_gc_time(
			DehydratedState {
				queries: vec![dehydrated_u32(&alpha, 0, 77, base_ts - 1_000)],
			},
			GcTime::Never,
		);
		assert_eq!(client.get_query_data(&alpha, &0), Some(77));
	}
}
