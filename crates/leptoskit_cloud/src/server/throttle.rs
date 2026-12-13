//! How often one caller may ask.
//!
//! Every operation is counted against who asked, once they are known: a
//! person by their account, whichever way they signed in; an API token by
//! its own ID, and with its organisation's other tokens; a worker by its
//! own ID; and everyone else by the address the request came from. An
//! operation sent over a live connection is counted as one sent alone is.
//! A caller past their [`Rate`] is answered `429` (`rate_limited`) until
//! the window ends. Sign-in and the OAuth provider
//! count their own attempts, in the database; these counters only keep one
//! caller from taking the control plane's time from the rest.
//!
//! The counters are fixed windows kept in this process's memory. A control
//! plane run as several processes allows each caller its rate in each of
//! them, and a restart forgets what was counted.
//!
//! Callers who are known and addresses are counted apart, so a flood of
//! addresses never costs a person, a token or a worker their turn.

use std::collections::HashMap;
use std::collections::hash_map::RandomState;
use std::hash::BuildHasher as _;
use std::net::IpAddr;
use std::net::SocketAddr;
use std::sync::Mutex;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering;
use std::time::Duration;
use std::time::Instant;
use std::time::SystemTime;
use std::time::UNIX_EPOCH;

use leptoskit_axum::axum::extract::ConnectInfo;
use leptoskit_db::Connection;
use leptoskit_db::Dialect;
use leptoskit_db::Statement;
use leptoskit_db::Value;
use leptoskit_rpc as rpc;
use uuid::Uuid;

/// Number of hash-sharded counter buckets for known callers and anonymous
/// addresses: power of two so shard lookup is a single bitmask, eliminating
/// global mutex contention under high concurrency.
const SHARDS: usize = 64;

/// The most addresses counted at once. Past it, an address not yet counted
/// shares one count with every other such address, [`OVERFLOW`] times one
/// address's: the counters can't be made to grow without end, and callers
/// who are known are counted elsewhere.
const MAX_ADDRESSES: usize = 100_000;

/// How many addresses' worth of requests the addresses that found no room
/// share.
const OVERFLOW: u32 = 100;

/// What the addresses that found no room are counted under.
const OVERFLOW_KEY: &str = "address:others";

/// How many counters there are globally before ended windows are forgotten.
const SWEEP_AT: usize = 10_000;

/// Per-shard threshold before a bucket sweeps its own ended windows.
const SHARD_SWEEP_AT: usize = SWEEP_AT.div_ceil(SHARDS);

/// The least time between two passes that forget ended windows: a pass
/// reads every counter, so a full map isn't swept on every request.
const SWEEP_EVERY: Duration = Duration::from_secs(10);

/// Milliseconds between global address-table expiry sweeps.
const SWEEP_EVERY_MS: u64 = 10_000;

/// Sentinel value for [`Throttle::last_address_sweep_ms`] before any sweep.
const NEVER_SWEPT: u64 = u64::MAX;

/// At most `max` requests in each `window`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rate {
	pub max: u32,
	pub window: Duration,
}

impl Rate {
	/// At most `max` requests a minute.
	#[must_use]
	pub const fn a_minute(max: u32) -> Self {
		Self {
			max,
			window: Duration::from_mins(1),
		}
	}
}

/// How often each kind of caller may ask.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RateLimits {
	/// A person, over the console and the CLI together.
	pub person: Rate,
	/// One API token.
	pub token: Rate,
	/// All of one organisation's API tokens together: an organisation may
	/// make many tokens, and they don't multiply what it may ask.
	pub organization_tokens: Rate,
	/// One worker: claims, renewals, logs and reports.
	pub worker: Rate,
	/// One address, for requests that are nobody's: no credential, or one
	/// that isn't anyone's.
	pub anonymous: Rate,
	/// One organisation's checkout and portal pages, each of which is a
	/// call to the payment provider.
	pub payment_pages: Rate,
}

impl Default for RateLimits {
	/// 600 a minute for a person and for a token, 3000 for an
	/// organisation's tokens together, 6000 for a worker, 120 for an
	/// address nobody is signed in from, and 10 payment pages in ten
	/// minutes for an organisation.
	fn default() -> Self {
		Self {
			person: Rate::a_minute(600),
			token: Rate::a_minute(600),
			organization_tokens: Rate::a_minute(3000),
			worker: Rate::a_minute(6000),
			anonymous: Rate::a_minute(120),
			payment_pages: Rate {
				max: 10,
				window: Duration::from_mins(10),
			},
		}
	}
}

#[derive(Debug, Clone, Copy)]
struct Window {
	started: Instant,
	length: Duration,
	count: u32,
	/// Fixed Unix-epoch window start (seconds) when counted in distributed
	/// mode, so local short-circuiting aligns identically with the database
	/// fixed window. `None` for the in-memory sliding-start mode.
	fixed_window_start: Option<i64>,
}

impl Window {
	fn over(&self, now: Instant) -> bool {
		now.duration_since(self.started) >= self.length
	}
}

/// Fixed Unix-epoch window bounds for distributed database-backed rate limits.
#[derive(Debug, Clone, Copy)]
struct FixedWindow {
	window_start_secs: i64,
	expires_at_secs: i64,
	remaining: Duration,
}

fn fixed_window(rate: Rate, now: SystemTime) -> FixedWindow {
	let elapsed = now.duration_since(UNIX_EPOCH).unwrap_or_default();
	let now_secs = elapsed.as_secs();
	let window_secs = rate.window.as_secs().max(1);
	let window_start = (now_secs / window_secs) * window_secs;
	let expires_at = window_start.saturating_add(window_secs);
	let remaining = Duration::from_secs(expires_at)
		.saturating_sub(elapsed)
		.max(Duration::from_millis(1));
	FixedWindow {
		window_start_secs: i64::try_from(window_start).unwrap_or(i64::MAX),
		expires_at_secs: i64::try_from(expires_at).unwrap_or(i64::MAX),
		remaining,
	}
}

fn now_unix_secs() -> i64 {
	i64::try_from(
		SystemTime::now()
			.duration_since(UNIX_EPOCH)
			.unwrap_or_default()
			.as_secs(),
	)
	.unwrap_or(i64::MAX)
}

/// One shard's set of counters.
#[derive(Debug, Default)]
struct Counters {
	windows: HashMap<String, Window>,
	swept: Option<Instant>,
}

impl Counters {
	/// Forgets ended windows in this bucket and returns how many were removed.
	fn sweep_expired(&mut self, now: Instant) -> usize {
		let before = self.windows.len();
		self.windows.retain(|_, window| !window.over(now));
		self.swept = Some(now);
		before - self.windows.len()
	}

	/// Sweeps this bucket when it has grown past `threshold` and hasn't been
	/// swept within [`SWEEP_EVERY`], returning how many entries were removed.
	fn maybe_sweep(&mut self, now: Instant, threshold: usize) -> usize {
		if self.windows.len() >= threshold
			&& self
				.swept
				.is_none_or(|swept| now.duration_since(swept) >= SWEEP_EVERY)
		{
			self.sweep_expired(now)
		} else {
			0
		}
	}

	/// Counts one request under `key` with no upper bound on distinct keys.
	fn count_unbounded(&mut self, key: &str, rate: Rate, now: Instant) -> Result<(), Duration> {
		if let Some(window) = self.windows.get_mut(key)
			&& !window.over(now)
		{
			if window.count >= rate.max {
				return Err(window
					.length
					.saturating_sub(now.duration_since(window.started)));
			}

			window.count += 1;

			return Ok(());
		}

		if rate.max == 0 {
			return Err(rate.window);
		}

		self.maybe_sweep(now, SHARD_SWEEP_AT);
		self.windows.insert(
			key.to_owned(),
			Window {
				started: now,
				length: rate.window,
				count: 1,
				fixed_window_start: None,
			},
		);
		Ok(())
	}

	/// Local short-circuit pre-check for distributed fixed-window counting:
	/// if this replica has already observed `rate.max` hits in `fixed`,
	/// rejects immediately in memory without touching the database.
	fn count_fixed_unbounded(
		&mut self,
		key: &str,
		rate: Rate,
		now: Instant,
		fixed: FixedWindow,
	) -> Result<(), Duration> {
		if let Some(window) = self.windows.get_mut(key)
			&& window.fixed_window_start == Some(fixed.window_start_secs)
			&& !window.over(now)
		{
			if window.count >= rate.max {
				return Err(fixed.remaining);
			}

			window.count += 1;

			return Ok(());
		}

		if rate.max == 0 {
			return Err(fixed.remaining);
		}

		self.maybe_sweep(now, SHARD_SWEEP_AT);
		self.windows.insert(
			key.to_owned(),
			Window {
				started: now,
				length: fixed.remaining,
				count: 1,
				fixed_window_start: Some(fixed.window_start_secs),
			},
		);
		Ok(())
	}

	/// Marks `key` saturated locally for `fixed` once the database reports
	/// `hits > rate.max`, so subsequent flood traffic on this replica is
	/// dropped purely in memory.
	fn mark_fixed_exhausted(&mut self, key: &str, max: u32, now: Instant, fixed: FixedWindow) {
		if let Some(window) = self.windows.get_mut(key)
			&& window.fixed_window_start == Some(fixed.window_start_secs)
		{
			window.count = max;
			window.started = now;
			window.length = fixed.remaining;
		}
	}

	/// Counts one request for an address in this shard, respecting the shared
	/// `address_count` bound of [`MAX_ADDRESSES`]. Returns `None` when the
	/// address isn't tracked yet and the global bound is full.
	fn count_bounded(
		&mut self,
		key: &str,
		rate: Rate,
		now: Instant,
		address_count: &AtomicUsize,
	) -> Option<Result<(), Duration>> {
		if let Some(window) = self.windows.get_mut(key)
			&& !window.over(now)
		{
			if window.count >= rate.max {
				return Some(Err(window
					.length
					.saturating_sub(now.duration_since(window.started))));
			}

			window.count += 1;

			return Some(Ok(()));
		}

		if rate.max == 0 {
			return Some(Err(rate.window));
		}

		let removed = self.maybe_sweep(now, SHARD_SWEEP_AT);

		if removed > 0 {
			address_count.fetch_sub(removed, Ordering::Relaxed);
		}

		if let Some(window) = self.windows.get_mut(key) {
			// Overwrite an expired window for a key already accounted for.
			*window = Window {
				started: now,
				length: rate.window,
				count: 1,
				fixed_window_start: None,
			};

			return Some(Ok(()));
		}

		if !reserve_address_slot(address_count) {
			return None;
		}

		self.windows.insert(
			key.to_owned(),
			Window {
				started: now,
				length: rate.window,
				count: 1,
				fixed_window_start: None,
			},
		);
		Some(Ok(()))
	}

	/// Bounded local fixed-window pre-check for anonymous addresses.
	fn count_fixed_bounded(
		&mut self,
		key: &str,
		rate: Rate,
		now: Instant,
		fixed: FixedWindow,
		address_count: &AtomicUsize,
	) -> Option<Result<(), Duration>> {
		if let Some(window) = self.windows.get_mut(key)
			&& window.fixed_window_start == Some(fixed.window_start_secs)
			&& !window.over(now)
		{
			if window.count >= rate.max {
				return Some(Err(fixed.remaining));
			}

			window.count += 1;

			return Some(Ok(()));
		}

		if rate.max == 0 {
			return Some(Err(fixed.remaining));
		}

		let removed = self.maybe_sweep(now, SHARD_SWEEP_AT);

		if removed > 0 {
			address_count.fetch_sub(removed, Ordering::Relaxed);
		}

		if let Some(window) = self.windows.get_mut(key) {
			*window = Window {
				started: now,
				length: fixed.remaining,
				count: 1,
				fixed_window_start: Some(fixed.window_start_secs),
			};

			return Some(Ok(()));
		}

		if !reserve_address_slot(address_count) {
			return None;
		}

		self.windows.insert(
			key.to_owned(),
			Window {
				started: now,
				length: fixed.remaining,
				count: 1,
				fixed_window_start: Some(fixed.window_start_secs),
			},
		);
		Some(Ok(()))
	}
}

/// Atomically reserves one address slot below [`MAX_ADDRESSES`].
fn reserve_address_slot(address_count: &AtomicUsize) -> bool {
	let mut current = address_count.load(Ordering::Relaxed);

	loop {
		if current >= MAX_ADDRESSES {
			return false;
		}
		match address_count.compare_exchange_weak(
			current,
			current + 1,
			Ordering::Relaxed,
			Ordering::Relaxed,
		) {
			Ok(_) => return true,
			Err(observed) => current = observed,
		}
	}
}

/// The counters: 64 hash-sharded buckets for known callers and 64 for
/// anonymous addresses, plus a shared overflow bucket when [`MAX_ADDRESSES`]
/// is reached.
#[derive(Debug)]
pub(crate) struct Throttle {
	epoch: Instant,
	hasher: RandomState,
	known: [Mutex<Counters>; SHARDS],
	addresses: [Mutex<Counters>; SHARDS],
	address_count: AtomicUsize,
	last_address_sweep_ms: AtomicU64,
	overflow: Mutex<Counters>,
}

impl Default for Throttle {
	fn default() -> Self {
		Self {
			epoch: Instant::now(),
			hasher: RandomState::new(),
			known: std::array::from_fn(|_| Mutex::new(Counters::default())),
			addresses: std::array::from_fn(|_| Mutex::new(Counters::default())),
			address_count: AtomicUsize::new(0),
			last_address_sweep_ms: AtomicU64::new(NEVER_SWEPT),
			overflow: Mutex::new(Counters::default()),
		}
	}
}

fn refusal(wait: Duration) -> rpc::Error {
	rpc::Error::too_many(format!(
		"rate_limited: too many requests; try again in {} seconds",
		wait.as_secs().max(1)
	))
}

impl Throttle {
	fn shard_index(&self, key: &str) -> usize {
		let mask = u64::try_from(SHARDS - 1).unwrap_or(63);
		usize::try_from(self.hasher.hash_one(key) & mask).unwrap_or(0)
	}

	fn count(&self, key: &str, rate: Rate, now: Instant) -> Result<(), Duration> {
		let shard = &self.known[self.shard_index(key)];
		shard
			.lock()
			.unwrap_or_else(std::sync::PoisonError::into_inner)
			.count_unbounded(key, rate, now)
	}

	/// Sweeps expired entries across all address shards (and the overflow
	/// bucket) at most once per [`SWEEP_EVERY`], using a lock-free atomic
	/// timestamp gate so concurrent callers never contend on a global lock.
	/// Returns whether any address slots were freed. Never called while
	/// holding a shard lock.
	fn sweep_all_addresses(&self, now: Instant) -> bool {
		let now_ms = u64::try_from(now.saturating_duration_since(self.epoch).as_millis())
			.unwrap_or(NEVER_SWEPT - 1);
		let prev = self.last_address_sweep_ms.load(Ordering::Relaxed);

		if prev != NEVER_SWEPT && now_ms.saturating_sub(prev) < SWEEP_EVERY_MS {
			return false;
		}

		if self
			.last_address_sweep_ms
			.compare_exchange(prev, now_ms, Ordering::AcqRel, Ordering::Relaxed)
			.is_err()
		{
			return false;
		}

		let mut freed = 0;

		for shard in &self.addresses {
			let removed = shard
				.lock()
				.unwrap_or_else(std::sync::PoisonError::into_inner)
				.sweep_expired(now);
			freed += removed;
		}

		if freed > 0 {
			self.address_count.fetch_sub(freed, Ordering::Relaxed);
		}

		self.overflow
			.lock()
			.unwrap_or_else(std::sync::PoisonError::into_inner)
			.sweep_expired(now);
		freed > 0
	}

	fn count_address(
		&self,
		address: Option<IpAddr>,
		rate: Rate,
		now: Instant,
	) -> Result<(), Duration> {
		if self.address_count.load(Ordering::Relaxed) >= SWEEP_AT {
			self.sweep_all_addresses(now);
		}

		let key = address_key(address);
		let shard = &self.addresses[self.shard_index(&key)];

		if let Some(counted) = shard
			.lock()
			.unwrap_or_else(std::sync::PoisonError::into_inner)
			.count_bounded(&key, rate, now, &self.address_count)
		{
			return counted;
		}

		// The address table is full. Try a throttled global expiry sweep so
		// expired windows in other shards release room before overflowing.
		if self.sweep_all_addresses(now)
			&& let Some(counted) = shard
				.lock()
				.unwrap_or_else(std::sync::PoisonError::into_inner)
				.count_bounded(&key, rate, now, &self.address_count)
		{
			return counted;
		}

		let overflow_rate = Rate {
			max: rate.max.saturating_mul(OVERFLOW),
			window: rate.window,
		};
		self.overflow
			.lock()
			.unwrap_or_else(std::sync::PoisonError::into_inner)
			.count_unbounded(OVERFLOW_KEY, overflow_rate, now)
	}

	/// Counts one request under `key`, which names a caller who is known:
	/// someone or something with a row of its own, so there are only as
	/// many keys as there are of those.
	///
	/// # Errors
	///
	/// `TooMany` (`rate_limited`) when `rate` is already used up.
	pub(crate) fn hit(&self, key: &str, rate: Rate) -> rpc::Result<()> {
		self.count(key, rate, Instant::now()).map_err(refusal)
	}

	/// Counts one request from `address`, for a caller who is nobody.
	///
	/// # Errors
	///
	/// `TooMany` (`rate_limited`) when `rate` is already used up.
	pub(crate) fn hit_address(&self, address: Option<IpAddr>, rate: Rate) -> rpc::Result<()> {
		self.count_address(address, rate, Instant::now())
			.map_err(refusal)
	}

	/// Counts one request under `key`, using the lock-free in-memory shard
	/// when `distributed` is `false` or checking the local shard first and
	/// then performing an atomic fixed-window upsert in `rate_limit_windows`
	/// when `distributed` is `true`.
	///
	/// # Errors
	///
	/// `TooMany` (`rate_limited`) when `rate` is already used up, or a
	/// database error when the distributed counter query fails.
	pub(crate) async fn check(
		&self,
		conn: &impl Connection,
		distributed: bool,
		key: &str,
		rate: Rate,
	) -> rpc::Result<()> {
		if !distributed {
			return self.hit(key, rate);
		}

		self.hit_distributed(conn, key, rate).await
	}

	/// Counts one anonymous request from `address`, using local-only counting
	/// when `distributed` is `false` or local pre-check + atomic database
	/// fixed-window upsert when `distributed` is `true`.
	///
	/// # Errors
	///
	/// `TooMany` (`rate_limited`) when `rate` is already used up, or a
	/// database error when the distributed counter query fails.
	pub(crate) async fn check_address(
		&self,
		conn: &impl Connection,
		distributed: bool,
		address: Option<IpAddr>,
		rate: Rate,
	) -> rpc::Result<()> {
		if !distributed {
			return self.hit_address(address, rate);
		}

		self.hit_address_distributed(conn, address, rate).await
	}

	/// Distributed fixed-window check for a known caller `key`: rejects
	/// immediately from the local shard if this replica already observed
	/// `rate.max` hits in the current fixed window, otherwise atomically
	/// increments the shared `rate_limit_windows` row.
	pub(crate) async fn hit_distributed(
		&self,
		conn: &impl Connection,
		key: &str,
		rate: Rate,
	) -> rpc::Result<()> {
		let fixed = fixed_window(rate, SystemTime::now());
		let now = Instant::now();
		let shard_idx = self.shard_index(key);
		self.known[shard_idx]
			.lock()
			.unwrap_or_else(std::sync::PoisonError::into_inner)
			.count_fixed_unbounded(key, rate, now, fixed)
			.map_err(refusal)?;

		let hits = increment_window(conn, key, fixed).await?;

		if hits > i64::from(rate.max) {
			self.known[shard_idx]
				.lock()
				.unwrap_or_else(std::sync::PoisonError::into_inner)
				.mark_fixed_exhausted(key, rate.max, now, fixed);

			return Err(refusal(fixed.remaining));
		}

		Ok(())
	}

	/// Distributed fixed-window check for an anonymous `address`.
	pub(crate) async fn hit_address_distributed(
		&self,
		conn: &impl Connection,
		address: Option<IpAddr>,
		rate: Rate,
	) -> rpc::Result<()> {
		let fixed = fixed_window(rate, SystemTime::now());
		let now = Instant::now();
		let (effective_key, effective_rate, overflowed) = self
			.precheck_address_fixed(address, rate, now, fixed)
			.map_err(refusal)?;

		let hits = increment_window(conn, &effective_key, fixed).await?;

		if hits > i64::from(effective_rate.max) {
			if overflowed {
				self.overflow
					.lock()
					.unwrap_or_else(std::sync::PoisonError::into_inner)
					.mark_fixed_exhausted(&effective_key, effective_rate.max, now, fixed);
			} else {
				let shard_idx = self.shard_index(&effective_key);
				self.addresses[shard_idx]
					.lock()
					.unwrap_or_else(std::sync::PoisonError::into_inner)
					.mark_fixed_exhausted(&effective_key, effective_rate.max, now, fixed);
			}

			return Err(refusal(fixed.remaining));
		}

		Ok(())
	}

	/// Local fixed-window pre-check for an anonymous address, returning the
	/// database bucket key, effective rate, and whether the bounded address
	/// table overflowed into [`OVERFLOW_KEY`].
	fn precheck_address_fixed(
		&self,
		address: Option<IpAddr>,
		rate: Rate,
		now: Instant,
		fixed: FixedWindow,
	) -> Result<(String, Rate, bool), Duration> {
		if self.address_count.load(Ordering::Relaxed) >= SWEEP_AT {
			self.sweep_all_addresses(now);
		}

		let key = address_key(address);
		let shard = &self.addresses[self.shard_index(&key)];

		if let Some(counted) = shard
			.lock()
			.unwrap_or_else(std::sync::PoisonError::into_inner)
			.count_fixed_bounded(&key, rate, now, fixed, &self.address_count)
		{
			counted?;

			return Ok((key, rate, false));
		}

		if self.sweep_all_addresses(now)
			&& let Some(counted) = shard
				.lock()
				.unwrap_or_else(std::sync::PoisonError::into_inner)
				.count_fixed_bounded(&key, rate, now, fixed, &self.address_count)
		{
			counted?;

			return Ok((key, rate, false));
		}

		let overflow_rate = Rate {
			max: rate.max.saturating_mul(OVERFLOW),
			window: rate.window,
		};
		self.overflow
			.lock()
			.unwrap_or_else(std::sync::PoisonError::into_inner)
			.count_fixed_unbounded(OVERFLOW_KEY, overflow_rate, now, fixed)?;
		Ok((OVERFLOW_KEY.to_owned(), overflow_rate, true))
	}
}

/// Atomically increments (or creates) the shared fixed-window counter row in
/// `rate_limit_windows` and returns the new hit count.
async fn increment_window(
	conn: &impl Connection,
	bucket_key: &str,
	fixed: FixedWindow,
) -> rpc::Result<i64> {
	let sql = match conn.dialect() {
		Dialect::Postgres => {
			"INSERT INTO \"rate_limit_windows\" (\"id\", \"bucket_key\", \"window_start_secs\", \
			 \"expires_at_secs\", \"hits\") VALUES ($1, $2, $3, $4, 1) ON CONFLICT \
			 (\"bucket_key\", \"window_start_secs\") DO UPDATE SET \"hits\" = \
			 \"rate_limit_windows\".\"hits\" + 1 RETURNING \"hits\""
		}
		Dialect::Sqlite => {
			"INSERT INTO \"rate_limit_windows\" (\"id\", \"bucket_key\", \"window_start_secs\", \
			 \"expires_at_secs\", \"hits\") VALUES (?1, ?2, ?3, ?4, 1) ON CONFLICT \
			 (\"bucket_key\", \"window_start_secs\") DO UPDATE SET \"hits\" = \
			 \"rate_limit_windows\".\"hits\" + 1 RETURNING \"hits\""
		}
	};

	let rows = conn
		.fetch(Statement {
			sql: sql.to_owned(),
			args: vec![
				Value::Uuid(Uuid::now_v7()),
				Value::Text(bucket_key.to_owned()),
				Value::Int(fixed.window_start_secs),
				Value::Int(fixed.expires_at_secs),
			],
		})
		.await?;

	match rows.first().and_then(|row| row.first()) {
		Some(Value::Int(hits)) => Ok(*hits),
		_ => Err(rpc::Error::server(
			"rate_limit_windows upsert returned no hit count",
		)),
	}
}

/// Prunes up to `batch` expired `rate_limit_windows` rows whose
/// `expires_at_secs <= now`.
///
/// # Errors
///
/// When the database fails.
pub(crate) async fn prune_expired(conn: &impl Connection, batch: u64) -> rpc::Result<u32> {
	prune_expired_before(conn, now_unix_secs(), batch).await
}

async fn prune_expired_before(
	conn: &impl Connection,
	cutoff_secs: i64,
	batch: u64,
) -> rpc::Result<u32> {
	let sql = match conn.dialect() {
		Dialect::Postgres => {
			"DELETE FROM \"rate_limit_windows\" WHERE \"id\" IN (SELECT \"id\" FROM \
			 \"rate_limit_windows\" WHERE \"expires_at_secs\" <= $1 ORDER BY \"expires_at_secs\" \
			 ASC LIMIT $2)"
		}
		Dialect::Sqlite => {
			"DELETE FROM \"rate_limit_windows\" WHERE \"id\" IN (SELECT \"id\" FROM \
			 \"rate_limit_windows\" WHERE \"expires_at_secs\" <= ?1 ORDER BY \"expires_at_secs\" \
			 ASC LIMIT ?2)"
		}
	};

	let limit = i64::try_from(batch.max(1)).unwrap_or(i64::MAX);
	let deleted = conn
		.execute(Statement {
			sql: sql.to_owned(),
			args: vec![Value::Int(cutoff_secs), Value::Int(limit)],
		})
		.await?;
	Ok(u32::try_from(deleted).unwrap_or(u32::MAX))
}

/// The key requests from `address` are counted under: the address, or for
/// IPv6 its /64, since one network hands a machine all of that.
fn address_key(address: Option<IpAddr>) -> String {
	match address {
		Some(IpAddr::V4(address)) => format!("address:{address}"),
		Some(IpAddr::V6(address)) => {
			if let Some(address) = address.to_ipv4_mapped() {
				format!("address:{address}")
			} else {
				let [a, b, c, d, ..] = address.segments();
				format!("address:{a:x}:{b:x}:{c:x}:{d:x}::/64")
			}
		}
		None => "address:unknown".to_owned(),
	}
}

/// One address, as a proxy writes it: alone, or with a port.
fn one_address(text: &str) -> Option<IpAddr> {
	let text = text.trim();
	text.parse()
		.ok()
		.or_else(|| text.parse::<SocketAddr>().ok().map(|peer| peer.ip()))
}

/// Where `request` came from: the address in `header` when the control
/// plane is told a proxy in front of it sets one, and otherwise the
/// connection's own. The header's whole value must be one address, and the
/// last such header is read: a list is a client's word followed by a
/// proxy's, and a header a client sent comes before the one a proxy adds.
/// A request without the header, or with one that isn't an address, is
/// counted by its connection: never by nothing.
pub(crate) fn address(request: &http::request::Parts, header: Option<&str>) -> Option<IpAddr> {
	header
		.and_then(|name| request.headers.get_all(name).iter().next_back())
		.and_then(|value| value.to_str().ok())
		.and_then(one_address)
		.or_else(|| {
			request
				.extensions
				.get::<ConnectInfo<SocketAddr>>()
				.map(|ConnectInfo(peer)| peer.ip())
		})
}

#[cfg(test)]
mod tests {
	use std::sync::Arc;

	use super::*;

	fn total_known(throttle: &Throttle) -> usize {
		throttle
			.known
			.iter()
			.map(|shard| shard.lock().expect("the counters").windows.len())
			.sum()
	}

	fn total_addresses(throttle: &Throttle) -> usize {
		let sharded: usize = throttle
			.addresses
			.iter()
			.map(|shard| shard.lock().expect("the counters").windows.len())
			.sum();
		let overflow = throttle.overflow.lock().expect("overflow").windows.len();
		sharded + overflow
	}

	#[test]
	fn a_caller_is_counted_in_windows_of_their_own() {
		let throttle = Throttle::default();
		let rate = Rate {
			max: 2,
			window: Duration::from_secs(60),
		};
		let start = Instant::now();
		assert_eq!(throttle.count("person:a", rate, start), Ok(()));
		assert_eq!(throttle.count("person:a", rate, start), Ok(()));
		let later = start + Duration::from_secs(45);
		assert_eq!(
			throttle.count("person:a", rate, later),
			Err(Duration::from_secs(15))
		);
		// Someone else's count is their own.
		assert_eq!(throttle.count("person:b", rate, later), Ok(()));

		// A new window starts when the old one ends, not before.
		let next = start + Duration::from_secs(60);
		assert_eq!(throttle.count("person:a", rate, next), Ok(()));
		assert_eq!(throttle.count("person:a", rate, next), Ok(()));
		assert!(throttle.count("person:a", rate, next).is_err());
		// A rate of nothing lets nothing through.
		let none = Rate { max: 0, ..rate };
		assert_eq!(
			throttle.count("person:c", none, start),
			Err(Duration::from_secs(60))
		);
	}

	fn numbered(number: usize) -> Option<IpAddr> {
		u32::try_from(number)
			.ok()
			.map(|number| IpAddr::V4(std::net::Ipv4Addr::from(number)))
	}

	#[test]
	fn a_flood_of_addresses_costs_nobody_known_their_turn() {
		let throttle = Throttle::default();
		let rate = Rate::a_minute(1);
		let start = Instant::now();

		for address in 0..MAX_ADDRESSES {
			assert_eq!(
				throttle.count_address(numbered(address), rate, start),
				Ok(())
			);
		}

		// Full: an address already counted is counted as before, and the
		// ones that found no room share a count a hundred times as large.
		assert!(throttle.count_address(numbered(0), rate, start).is_err());

		for late in 0..OVERFLOW as usize {
			assert_eq!(
				throttle.count_address(numbered(MAX_ADDRESSES + late), rate, start),
				Ok(())
			);
		}

		assert!(
			throttle
				.count_address(numbered(MAX_ADDRESSES + 500), rate, start)
				.is_err()
		);
		assert_eq!(total_addresses(&throttle), MAX_ADDRESSES + 1);
		assert_eq!(
			throttle.address_count.load(Ordering::Relaxed),
			MAX_ADDRESSES
		);
		// Someone known is counted elsewhere, and has their turn.
		assert_eq!(throttle.count("person:a", rate, start), Ok(()));
		// Once the windows end they are forgotten, and there is room again.
		let next = start + Duration::from_secs(60);
		assert_eq!(
			throttle.count_address(numbered(MAX_ADDRESSES + 500), rate, next),
			Ok(())
		);
		assert_eq!(total_addresses(&throttle), 1);
		assert_eq!(throttle.address_count.load(Ordering::Relaxed), 1);
	}

	#[test]
	fn ended_windows_are_forgotten_now_and_then() {
		let throttle = Throttle::default();
		let rate = Rate::a_minute(1);
		let start = Instant::now();

		// Put `SHARD_SWEEP_AT` callers into one shard so the sweep threshold
		// and cooldown are exercised deterministically in that shard.
		let target_shard = throttle.shard_index("probe:seed");
		let mut keys = Vec::with_capacity(SHARD_SWEEP_AT + 3);
		let mut candidate = 0usize;

		while keys.len() < SHARD_SWEEP_AT + 3 {
			let key = format!("person:{candidate}");

			if throttle.shard_index(&key) == target_shard {
				keys.push(key);
			}

			candidate += 1;
		}

		for key in &keys[..SHARD_SWEEP_AT] {
			assert_eq!(throttle.count(key, rate, start), Ok(()));
		}

		let size = || total_known(&throttle);
		// Nothing has ended, so the pass forgets nothing, and nobody known
		// is ever refused for room.
		assert_eq!(throttle.count(&keys[SHARD_SWEEP_AT], rate, start), Ok(()));
		assert_eq!(size(), SHARD_SWEEP_AT + 1);
		// A pass was just made, so the next waits its turn.
		let ended = start + Duration::from_secs(70);
		assert_eq!(
			throttle.count(&keys[SHARD_SWEEP_AT + 1], rate, start + SWEEP_EVERY / 2),
			Ok(())
		);
		assert_eq!(size(), SHARD_SWEEP_AT + 2);
		assert_eq!(
			throttle.count(&keys[SHARD_SWEEP_AT + 2], rate, ended),
			Ok(())
		);
		assert_eq!(size(), 1);
	}

	fn exercise_worker_bucket(throttle: &Throttle, worker: usize, callers: usize, rate: Rate) {
		for idx in 0..callers {
			let key = format!("person:{worker}:{idx}");

			for _ in 0..5 {
				assert!(throttle.hit(&key, rate).is_ok());
			}

			assert!(throttle.hit(&key, rate).is_err());
		}

		for idx in 0..64 {
			let addr = numbered(worker * 1000 + idx);
			assert!(throttle.hit_address(addr, rate).is_ok());
		}
	}

	fn contend_hot_key(
		throttle: &Throttle,
		rate: Rate,
		allowed: &AtomicUsize,
		denied: &AtomicUsize,
	) {
		for _ in 0..20 {
			let counter = if throttle.hit("person:hot", rate).is_ok() {
				allowed
			} else {
				denied
			};

			counter.fetch_add(1, Ordering::Relaxed);
		}
	}

	#[test]
	fn sharded_throttle_handles_high_concurrency_accurately() {
		let throttle = Arc::new(Throttle::default());
		let rate = Rate::a_minute(5);
		let threads = 16usize;
		let callers_per_thread = 128usize;

		std::thread::scope(|scope| {
			for worker in 0..threads {
				let throttle = Arc::clone(&throttle);
				scope.spawn(move || {
					exercise_worker_bucket(&throttle, worker, callers_per_thread, rate);
				});
			}
		});

		assert_eq!(total_known(&throttle), threads * callers_per_thread);
		assert_eq!(throttle.address_count.load(Ordering::Relaxed), threads * 64);

		// Verify exact shared-key accounting under simultaneous contention.
		let shared_throttle = Arc::new(Throttle::default());
		let shared_rate = Rate::a_minute(50);
		let allowed = Arc::new(AtomicUsize::new(0));
		let denied = Arc::new(AtomicUsize::new(0));

		std::thread::scope(|scope| {
			for _ in 0..threads {
				let throttle = Arc::clone(&shared_throttle);
				let allowed = Arc::clone(&allowed);
				let denied = Arc::clone(&denied);
				scope.spawn(move || {
					contend_hot_key(&throttle, shared_rate, &allowed, &denied);
				});
			}
		});

		assert_eq!(allowed.load(Ordering::Relaxed), 50);
		assert_eq!(denied.load(Ordering::Relaxed), threads * 20 - 50);
	}

	#[test]
	fn an_ipv6_address_is_counted_by_its_network() {
		let key = |text: &str| address_key(Some(text.parse().expect("an address")));
		assert_eq!(key("203.0.113.7"), "address:203.0.113.7");
		assert_eq!(key("::ffff:203.0.113.7"), "address:203.0.113.7");
		assert_eq!(
			key("2001:db8:1:2:aaaa:bbbb:cccc:dddd"),
			key("2001:db8:1:2::1")
		);
		assert_ne!(key("2001:db8:1:2::1"), key("2001:db8:1:3::1"));
		assert_eq!(address_key(None), "address:unknown");
	}

	#[test]
	fn an_address_is_the_proxys_word_only_when_told_so() {
		let request = |forwarded: Option<&str>, peer: Option<&str>| {
			let mut builder = http::Request::builder();

			if let Some(forwarded) = forwarded {
				builder = builder.header("x-real-ip", forwarded);
			}

			let (mut parts, ()) = builder.body(()).expect("a request").into_parts();

			if let Some(peer) = peer {
				let peer: SocketAddr = peer.parse().expect("an address");
				parts.extensions.insert(ConnectInfo(peer));
			}

			parts
		};
		let direct = request(Some("198.51.100.1"), Some("203.0.113.7:4000"));
		// Not told of a proxy, the header is anyone's to write.
		assert_eq!(address(&direct, None), "203.0.113.7".parse().ok());
		assert_eq!(
			address(&direct, Some("x-real-ip")),
			"198.51.100.1".parse().ok()
		);
		assert_eq!(
			address(&request(Some("[2001:db8::1]:443"), None), Some("x-real-ip")),
			"2001:db8::1".parse().ok()
		);
		// A list is partly the client's word, so it is nobody's: the
		// connection's address is counted, as it is with no header or one
		// that isn't an address.
		for wrong in [Some("198.51.100.1, 10.0.0.1"), Some("not one"), None] {
			assert_eq!(
				address(&request(wrong, Some("203.0.113.7:4000")), Some("x-real-ip")),
				"203.0.113.7".parse().ok(),
				"{wrong:?}"
			);
		}

		assert_eq!(address(&request(None, None), Some("x-real-ip")), None);
		// A header the client sent comes before the proxy's own.
		let (mut twice, ()) = http::Request::builder()
			.header("x-real-ip", "198.51.100.1")
			.header("x-real-ip", "192.0.2.9")
			.body(())
			.expect("a request")
			.into_parts();
		twice.extensions.insert(ConnectInfo(
			"203.0.113.7:4000"
				.parse::<SocketAddr>()
				.expect("an address"),
		));
		assert_eq!(address(&twice, Some("x-real-ip")), "192.0.2.9".parse().ok());
	}

	#[test]
	fn fixed_window_aligns_to_unix_boundaries() {
		let rate = Rate::a_minute(4);
		let at = UNIX_EPOCH + Duration::from_secs(125);
		let window = fixed_window(rate, at);
		assert_eq!(window.window_start_secs, 120);
		assert_eq!(window.expires_at_secs, 180);
		assert_eq!(window.remaining, Duration::from_secs(55));
	}

	#[tokio::test]
	async fn distributed_throttle_shares_counts_short_circuits_locally_and_prunes_expired() {
		let db = leptoskit_db::testing::sqlite_migrated(crate::MIGRATIONS)
			.await
			.system("throttle unit test");
		let rate = Rate {
			max: 4,
			window: Duration::from_hours(1),
		};
		let replica_a = Throttle::default();
		let replica_b = Throttle::default();

		// 2 hits on A + 2 hits on B reach the shared limit of 4.
		replica_a
			.check(&db, true, "person:shared", rate)
			.await
			.expect("hit 1");
		replica_a
			.check(&db, true, "person:shared", rate)
			.await
			.expect("hit 2");
		replica_b
			.check(&db, true, "person:shared", rate)
			.await
			.expect("hit 3");
		replica_b
			.check(&db, true, "person:shared", rate)
			.await
			.expect("hit 4");

		// 5th hit on A hits DB (hits = 5 > 4), rejects, and saturates A's local
		// shard.
		let err = replica_a
			.check(&db, true, "person:shared", rate)
			.await
			.expect_err("5th hit refused");
		assert!(matches!(err, rpc::Error::TooMany(_)), "{err:?}");

		let read_hits = || async {
			let rows = crate::tables::RateLimitWindow::query()
				.filter(|row| row.bucket_key.eq("person:shared"))
				.all(&db)
				.await
				.expect("query");
			assert_eq!(rows.len(), 1);
			rows[0].hits
		};
		assert_eq!(read_hits().await, 5);

		// A subsequent flood hit on A is short-circuited in memory without
		// touching the DB.
		let err = replica_a
			.check(&db, true, "person:shared", rate)
			.await
			.expect_err("local short-circuit");
		assert!(matches!(err, rpc::Error::TooMany(_)), "{err:?}");
		assert_eq!(
			read_hits().await,
			5,
			"local short-circuit must not hit the DB again"
		);

		// B also rejects when checking the shared DB.
		let err = replica_b
			.check(&db, true, "person:shared", rate)
			.await
			.expect_err("B refused");
		assert!(matches!(err, rpc::Error::TooMany(_)), "{err:?}");

		// Insert 3 expired windows and verify bounded pruning deletes only
		// expired rows.
		let now_secs = now_unix_secs();

		for idx in 0..3_i64 {
			crate::tables::NewRateLimitWindow {
				bucket_key: format!("person:expired-{idx}"),
				window_start_secs: now_secs - 120 - idx,
				expires_at_secs: now_secs - 10 - idx,
				hits: 2,
			}
			.insert(&db)
			.await
			.expect("insert expired");
		}

		assert_eq!(
			prune_expired_before(&db, now_secs, 2)
				.await
				.expect("prune 2"),
			2
		);
		assert_eq!(
			prune_expired_before(&db, now_secs, 10)
				.await
				.expect("prune rest"),
			1
		);
		assert_eq!(
			prune_expired_before(&db, now_secs, 10)
				.await
				.expect("prune none"),
			0
		);
		let remaining = crate::tables::RateLimitWindow::query()
			.all(&db)
			.await
			.expect("remaining");
		assert_eq!(remaining.len(), 1);

		assert_eq!(remaining[0].bucket_key, "person:shared");
	}
}
