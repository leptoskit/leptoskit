//! Rate limits: a token bucket per `distinct_id`, in memory, so one hot
//! sender (a load test, a bot, a client stuck in a loop) can't fill the
//! writer's queue for everyone else. Server events bypass visitor limits.
//! Managed collectors also share one budget across all event sources.

use std::collections::HashMap;
use std::hash::BuildHasher as _;
use std::hash::RandomState;
use std::sync::Mutex;
use std::sync::MutexGuard;
use std::sync::PoisonError;
use std::time::Duration;
use std::time::Instant;

use super::accept::Row;
use super::accept::Source;

/// A bucket's size and how fast it refills.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rate {
	/// Events a second, sustained.
	pub per_second: f64,
	/// Events at once, from a full bucket.
	pub burst: f64,
}

impl Rate {
	/// Each `distinct_id`'s default: 100 events a second, 2,000 at once.
	pub const PER_DISTINCT_ID: Self = Self {
		per_second: 100.0,
		burst: 2_000.0,
	};
}

struct Bucket {
	tokens: f64,
	at: Instant,
}

impl Bucket {
	fn refill(&mut self, rate: Rate, now: Instant) {
		// Concurrent submissions can acquire the lock out of timestamp order.
		let now = now.max(self.at);
		let elapsed = now.duration_since(self.at).as_secs_f64();
		self.tokens = (self.tokens + elapsed * rate.per_second).min(rate.burst);
		self.at = now;
	}
}

const MANAGED_EVENTS: Rate = Rate {
	per_second: 200.0,
	burst: 2_000.0,
};

/// Sweep refilled buckets at this threshold. Managed collectors also use
/// it as a hard cap so slow or disabled refill cannot grow the map forever.
const SWEEP_AT: usize = 100_000;

/// Cap inactivity even for buckets that refill very slowly or never.
const MANAGED_IDLE: Duration = Duration::from_hours(1);

#[derive(Eq, Hash, PartialEq)]
enum Sender {
	Exact(String),
	Managed([u64; 2]),
}

/// Token buckets by sender, such as a `distinct_id`.
pub struct Limiter {
	rate: Option<Rate>,
	buckets: Mutex<Buckets>,
}

#[derive(Default)]
struct Buckets {
	visitors: HashMap<Sender, Bucket>,
	managed: Option<Managed>,
}

struct Managed {
	keys: [RandomState; 2],
	events: Bucket,
	last_sweep: Instant,
}

impl Limiter {
	pub fn new(rate: Rate) -> Self {
		Self {
			rate: Some(rate),
			buckets: Mutex::default(),
		}
	}

	/// A managed limiter runs before commit, even for rejected submissions.
	/// Keep only a fingerprint keyed independently for this instance.
	pub(super) fn managed(rate: Option<Rate>) -> Self {
		let now = Instant::now();
		Self {
			rate,
			buckets: Mutex::new(Buckets {
				managed: Some(Managed {
					keys: [RandomState::new(), RandomState::new()],
					events: Bucket {
						tokens: MANAGED_EVENTS.burst,
						at: now,
					},
					last_sweep: now,
				}),
				..Buckets::default()
			}),
		}
	}

	pub(super) fn expire_idle(&self, now: Instant) {
		let mut buckets = self.buckets.lock().unwrap_or_else(PoisonError::into_inner);

		if let Some(rate) = self.rate {
			buckets.expire(rate, now);
		}
	}

	#[cfg(test)]
	pub(super) fn bucket_count(&self) -> usize {
		self.buckets.lock().unwrap().visitors.len()
	}

	/// Removes from `rows` those over the applicable limits at `now`,
	/// and returns how many it removed.
	pub fn admit(&self, rows: &mut Vec<Row>, now: Instant) -> u32 {
		let mut buckets = self.buckets(now);
		let before = rows.len();

		rows.retain(|row| {
			// Check headroom before allocating a visitor bucket. Charge the
			// collector only if the visitor also qualifies.
			if let Some(managed) = &buckets.managed
				&& managed.events.tokens < 1.0
			{
				return false;
			}

			if row.source != Source::Server
				&& let Some(rate) = self.rate
				&& !buckets.take_from(rate, &row.distinct_id, now)
			{
				return false;
			}

			if let Some(managed) = &mut buckets.managed {
				managed.events.tokens -= 1.0;
			}

			true
		});
		(before - rows.len()) as u32
	}

	/// Whether `sender` is within its limit at `now`, counting this once.
	pub fn take(&self, sender: &str, now: Instant) -> bool {
		self.rate
			.is_none_or(|rate| self.buckets(now).take_from(rate, sender, now))
	}

	fn buckets(&self, now: Instant) -> MutexGuard<'_, Buckets> {
		let mut buckets = self.buckets.lock().unwrap_or_else(PoisonError::into_inner);
		let count = buckets.visitors.len();

		if let Some(managed) = &mut buckets.managed {
			managed.events.refill(MANAGED_EVENTS, now);

			// A full map of slow-refilling visitors must not force a scan on every request.
			if count >= SWEEP_AT
				&& now.duration_since(managed.last_sweep) >= Duration::from_secs(1)
				&& let Some(rate) = self.rate
			{
				managed.last_sweep = now;
				buckets.expire(rate, now);
			}
		} else if count > SWEEP_AT
			&& let Some(rate) = self.rate
		{
			let full = rate.burst / rate.per_second.max(f64::MIN_POSITIVE);
			buckets
				.visitors
				.retain(|_, bucket| now.duration_since(bucket.at).as_secs_f64() < full);
		}

		buckets
	}
}

impl Buckets {
	fn expire(&mut self, rate: Rate, now: Instant) {
		self.visitors.retain(|_, bucket| {
			let idle = now.duration_since(bucket.at);
			idle < MANAGED_IDLE && bucket.tokens + idle.as_secs_f64() * rate.per_second < rate.burst
		});
	}

	fn take_from(&mut self, rate: Rate, sender: &str, now: Instant) -> bool {
		let key = if let Some(managed) = &self.managed {
			let [a, b] = &managed.keys;
			let key = Sender::Managed([a.hash_one(sender), b.hash_one(sender)]);

			if rate.burst < 1.0
				|| (self.visitors.len() >= SWEEP_AT && !self.visitors.contains_key(&key))
			{
				return false;
			}

			key
		} else {
			Sender::Exact(sender.to_owned())
		};
		let bucket = self.visitors.entry(key).or_insert(Bucket {
			tokens: rate.burst,
			at: now,
		});
		bucket.refill(rate, now);
		let has_token = bucket.tokens >= 1.0;

		if has_token {
			bucket.tokens -= 1.0;
		}

		has_token
	}
}

#[cfg(test)]
mod tests {
	use uuid::Uuid;

	use super::*;

	fn row(distinct_id: &str, source: Source) -> Row {
		Row {
			uuid: Uuid::nil(),
			name: "event".into(),
			distinct_id: distinct_id.into(),
			timestamp: leptoskit_db::now(),
			session_id: None,
			context_id: 0,
			properties: "{}".into(),
			source,
		}
	}

	fn rows(distinct_id: &str, count: usize) -> Vec<Row> {
		(0..count)
			.map(|_| row(distinct_id, Source::Client))
			.collect()
	}

	#[test]
	fn managed_sources_share_one_burst_and_refill_per_instance() {
		let first = Limiter::managed(Some(Rate {
			per_second: 0.0,
			burst: 1.0,
		}));
		let second = Limiter::managed(None);
		let now = Instant::now();

		// A hot visitor cannot spend the rest of the collector's budget.
		assert_eq!(first.admit(&mut rows("hot", 3), now), 2);
		let mut rotating: Vec<_> = (0..1_998)
			.map(|i| row(&i.to_string(), Source::Http))
			.collect();
		assert_eq!(first.admit(&mut rotating, now), 0);

		let mut server = vec![row("hot", Source::Server); 2];
		assert_eq!(first.admit(&mut server, now), 1);
		assert_eq!(server.len(), 1);

		let mut rejected: Vec<_> = (0..5_000)
			.map(|i| row(&format!("new-{i}"), Source::Client))
			.collect();
		assert_eq!(first.admit(&mut rejected, now), 5_000);
		assert_eq!(first.bucket_count(), 1_999);

		assert_eq!(second.admit(&mut rows("guest", 2_001), now), 1);
		assert_eq!(second.bucket_count(), 0);

		let later = now + Duration::from_millis(500);
		assert_eq!(first.admit(&mut rows("hot", 1), later), 1);
		let mut refill = vec![row("system", Source::Server); 101];
		assert_eq!(first.admit(&mut refill, later), 1);
		assert_eq!(first.admit(&mut rows("late", 1), now), 1);
		assert_eq!(first.admit(&mut rows("late", 1), later), 1);
		assert_eq!(first.admit(&mut refill, later + Duration::from_secs(1)), 0);
	}

	#[test]
	fn stale_submissions_cannot_refill_a_visitor_twice() {
		let limiter = Limiter::managed(Some(Rate {
			per_second: 1.0,
			burst: 1.0,
		}));
		let start = Instant::now();
		let admitted = [0, 1, 0, 1, 2].map(|seconds| {
			let now = start + Duration::from_secs(seconds);
			limiter.admit(&mut rows("visitor", 1), now) == 0
		});

		assert_eq!(admitted, [true, true, false, false, true]);
	}

	#[test]
	fn managed_visitor_capacity_preserves_existing_limits_until_expiry() {
		let limiter = Limiter::managed(Some(Rate {
			per_second: 0.0,
			burst: 2.0,
		}));
		let now = Instant::now();

		for i in 0..SWEEP_AT {
			assert!(limiter.take(&i.to_string(), now));
		}

		let later = now + Duration::from_secs(1);
		assert_eq!(limiter.admit(&mut rows("new", 1), later), 1);
		assert_eq!(limiter.admit(&mut rows("0", 2), later), 1);
		assert_eq!(limiter.bucket_count(), SWEEP_AT);
		assert_eq!(limiter.admit(&mut rows("new", 1), now + MANAGED_IDLE), 0);
		assert_eq!(limiter.bucket_count(), 2);
	}

	#[test]
	fn managed_buckets_hold_only_fingerprints_and_refill_independently() {
		let limiter = Limiter::managed(Some(Rate {
			per_second: 2.0,
			burst: 2.0,
		}));
		let now = Instant::now();
		assert_eq!(limiter.admit(&mut rows("hot", 4), now), 2);
		assert_eq!(limiter.admit(&mut rows("other", 1), now), 0);
		let mut server = vec![row("hot", Source::Server), row("server", Source::Server)];
		assert_eq!(limiter.admit(&mut server, now), 0);
		assert_eq!(limiter.bucket_count(), 2);
		assert!(
			limiter
				.buckets
				.lock()
				.unwrap()
				.visitors
				.keys()
				.all(|key| matches!(key, Sender::Managed(_)))
		);

		let later = now + Duration::from_millis(500);
		limiter.expire_idle(later);
		assert_eq!(limiter.bucket_count(), 1, "only the other visitor refilled");
		assert_eq!(limiter.admit(&mut rows("hot", 2), later), 1);
		limiter.expire_idle(later + Duration::from_secs(1));
		assert_eq!(limiter.bucket_count(), 0);
	}

	#[test]
	fn sweeps_keep_active_slow_and_zero_refill_buckets_but_bound_inactivity() {
		for per_second in [0.0, 1.0 / 7200.0] {
			let limiter = Limiter::managed(Some(Rate {
				per_second,
				burst: 1.0,
			}));
			let start = Instant::now();
			assert!(limiter.take("idle", start));
			assert!(limiter.take("active", start));
			let before = start + Duration::from_secs(3599);
			limiter.expire_idle(before);
			assert_eq!(limiter.bucket_count(), 2);
			assert!(!limiter.take("active", before));
			let hour = start + Duration::from_hours(1);
			limiter.expire_idle(hour);
			assert_eq!(limiter.bucket_count(), 1);
			assert!(!limiter.take("active", hour));
			assert!(limiter.take("idle", hour));
			limiter.expire_idle(hour + Duration::from_hours(1));
			assert_eq!(limiter.bucket_count(), 0);
		}
	}

	#[test]
	fn a_hot_id_is_limited_and_others_are_not() {
		let limiter = Limiter::new(Rate {
			per_second: 10.0,
			burst: 5.0,
		});
		let now = Instant::now();
		let mut hot = rows("bot", 8);
		assert_eq!(limiter.admit(&mut hot, now), 3);
		assert_eq!(hot.len(), 5);

		let mut person = rows("person", 2);
		assert_eq!(limiter.admit(&mut person, now), 0);

		let mut later = rows("bot", 3);
		assert_eq!(
			limiter.admit(&mut later, now + Duration::from_millis(200)),
			1,
			"0.2 s refills two"
		);
	}

	#[test]
	fn the_app_s_own_events_are_not_limited() {
		let limiter = Limiter::new(Rate {
			per_second: 1.0,
			burst: 1.0,
		});
		let mut server: Vec<Row> = (0..50).map(|_| row("system", Source::Server)).collect();
		assert_eq!(limiter.admit(&mut server, Instant::now()), 0);
	}
}
