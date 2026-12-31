//! Rate limits: a token bucket per `distinct_id`, in memory, so one hot
//! sender (a load test, a bot, a client stuck in a loop) can't fill the
//! writer's queue for everyone else. The app's own events, sent as the
//! server, aren't limited.
//!
//! The defaults are far above what a person's device sends, so a real
//! client never meets them. Events over the limit are dropped, counted in
//! the answer, and recorded as an ingestion warning.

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

/// Buckets past this many are swept of those that have refilled, so ids
/// seen once don't hold memory forever.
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
	rate: Rate,
	keys: Option<[RandomState; 2]>,
	buckets: Mutex<HashMap<Sender, Bucket>>,
}

impl Limiter {
	pub fn new(rate: Rate) -> Self {
		Self {
			rate,
			keys: None,
			buckets: Mutex::new(HashMap::new()),
		}
	}

	/// A managed limiter runs before commit, even for rejected submissions.
	/// Keep only a fingerprint keyed independently for this instance.
	pub(super) fn managed(rate: Rate) -> Self {
		Self {
			keys: Some([RandomState::new(), RandomState::new()]),
			..Self::new(rate)
		}
	}

	pub(super) fn expire_idle(&self, now: Instant) {
		let mut buckets = self.buckets.lock().unwrap_or_else(PoisonError::into_inner);
		buckets.retain(|_, bucket| {
			let idle = now.duration_since(bucket.at);
			idle < MANAGED_IDLE
				&& bucket.tokens + idle.as_secs_f64() * self.rate.per_second < self.rate.burst
		});
	}

	#[cfg(test)]
	pub(super) fn bucket_count(&self) -> usize {
		self.buckets.lock().unwrap().len()
	}

	/// Removes from `rows` those over their `distinct_id`'s limit at `now`,
	/// and returns how many it removed.
	pub fn admit(&self, rows: &mut Vec<Row>, now: Instant) -> u32 {
		let mut buckets = self.buckets(now);
		let before = rows.len();
		rows.retain(|row| {
			row.source == Source::Server || self.take_from(&mut buckets, &row.distinct_id, now)
		});
		(before - rows.len()) as u32
	}

	/// Whether `sender` is within its limit at `now`, counting this once.
	pub fn take(&self, sender: &str, now: Instant) -> bool {
		self.take_from(&mut self.buckets(now), sender, now)
	}

	/// The buckets, without the refilled ones once there are too many.
	fn buckets(&self, now: Instant) -> MutexGuard<'_, HashMap<Sender, Bucket>> {
		let mut buckets = self.buckets.lock().unwrap_or_else(PoisonError::into_inner);

		if buckets.len() > SWEEP_AT {
			let full = self.rate.burst / self.rate.per_second.max(f64::MIN_POSITIVE);
			buckets.retain(|_, bucket| now.duration_since(bucket.at).as_secs_f64() < full);
		}

		buckets
	}

	fn take_from(&self, buckets: &mut HashMap<Sender, Bucket>, sender: &str, now: Instant) -> bool {
		let key = match &self.keys {
			Some([a, b]) => Sender::Managed([a.hash_one(sender), b.hash_one(sender)]),
			None => Sender::Exact(sender.to_owned()),
		};
		let bucket = buckets.entry(key).or_insert(Bucket {
			tokens: self.rate.burst,
			at: now,
		});
		let refill = now.duration_since(bucket.at).as_secs_f64() * self.rate.per_second;
		bucket.tokens = (bucket.tokens + refill).min(self.rate.burst);
		bucket.at = now;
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
	fn managed_buckets_hold_only_fingerprints_and_refill_independently() {
		let limiter = Limiter::managed(Rate {
			per_second: 2.0,
			burst: 2.0,
		});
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
			let limiter = Limiter::managed(Rate {
				per_second,
				burst: 1.0,
			});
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
