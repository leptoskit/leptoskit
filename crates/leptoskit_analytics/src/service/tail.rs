//! The tail ring (§11, minimal): the last events the writer stored, in
//! memory, each with a sequence number. The `live_events` stream reads it,
//! so a live tail page sees events as they land, filtered server-side,
//! with the matched rate beside them. It is not durable: a restart starts
//! the sequence over, and a client that missed more than the ring holds is
//! told so.
//!
//! §11's resumable stream with sampling, pause, and the faceted filter
//! syntax is step 5's work; this is the ring and the stream it feeds.

#[cfg(feature = "service")]
use std::collections::VecDeque;
#[cfg(feature = "service")]
use std::sync::Arc;

#[cfg(feature = "service")]
use leptoskit_db::Timestamp;
use leptoskit_rpc as rpc;
use serde::Deserialize;
use serde::Serialize;
#[cfg(feature = "service")]
use tokio::sync::OwnedSemaphorePermit;
#[cfg(feature = "service")]
use tokio::sync::Semaphore;

#[cfg(feature = "service")]
use super::accept::Row;

#[cfg(feature = "service")]
/// The most events the ring holds, §11's default. Dropping beyond it only
/// loses what a tail can't show anyway: a reconnecting client that missed
/// more than this is told how far behind it is.
const CAPACITY: usize = 10_000;

/// One stored event, as the tail carries it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct TailEvent {
	/// Where the stream reached with this event: each stored event takes
	/// the next number.
	pub seq: u64,
	pub name: String,
	pub distinct_id: String,
	/// When it happened, corrected for the client's clock, as RFC 3339.
	pub timestamp: String,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub session_id: Option<String>,
	/// The event's own properties, as a JSON object.
	pub properties: serde_json::Value,
}

impl rpc::Resumable for TailEvent {
	type Cursor = u64;

	fn cursor(&self) -> u64 {
		self.seq
	}
}

#[cfg(feature = "service")]
/// The ring itself. Cloning [`Ingest`](super::Ingest) shares one ring.
#[derive(Default)]
pub struct Tail {
	events: std::sync::Mutex<Ring>,
	budget: Option<Budget>,
}

#[cfg(feature = "service")]
struct Budget {
	limit: usize,
	local: Arc<Semaphore>,
	process: Arc<Semaphore>,
}

#[cfg(feature = "service")]
const MANAGED_BYTES: usize = 4 << 20;

#[cfg(feature = "service")]
struct Entry {
	received: Timestamp,
	seq: u64,
	name: String,
	distinct_id: String,
	timestamp: String,
	session_id: Option<String>,
	properties: Properties,
}

#[cfg(feature = "service")]
enum Properties {
	Parsed(serde_json::Value),
	// Keep the compact payload charged to the ring. Small JSON values can
	// expand into many heap allocations when materialized for a reader.
	Managed {
		json: Box<str>,
		_local: OwnedSemaphorePermit,
		_process: OwnedSemaphorePermit,
	},
}

#[cfg(feature = "service")]
impl Entry {
	fn event(&self) -> TailEvent {
		let properties = match &self.properties {
			Properties::Parsed(value) => value.clone(),
			Properties::Managed { json, .. } => serde_json::from_str(json).unwrap_or_default(),
		};

		TailEvent {
			seq: self.seq,
			name: self.name.clone(),
			distinct_id: self.distinct_id.clone(),
			timestamp: self.timestamp.clone(),
			session_id: self.session_id.clone(),
			properties,
		}
	}
}

#[cfg(feature = "service")]
#[derive(Default)]
struct Ring {
	events: VecDeque<Entry>,
	/// Prevent a delayed append from reintroducing a swept event.
	expired_through: Option<Timestamp>,
	/// The sequence number the next stored event takes. 1-based, so `0`
	/// means nothing stored yet.
	next_seq: u64,
}

#[cfg(feature = "service")]
impl Tail {
	/// Receipt order can differ from sequence order when requests overlap.
	pub(super) fn expire(&self, cutoff: Timestamp) {
		let mut ring = self
			.events
			.lock()
			.unwrap_or_else(std::sync::PoisonError::into_inner);
		ring.expired_through = Some(ring.expired_through.map_or(cutoff, |old| old.max(cutoff)));
		ring.events.retain(|event| event.received > cutoff);
		self.trim_storage(&mut ring.events);
	}

	/// Dropping entries returns their permits but leaves the deque allocated.
	/// Trim once per sweep or batch and leave room for growth to avoid churn.
	fn trim_storage(&self, events: &mut VecDeque<Entry>) {
		if self.budget.is_some() && events.len() <= events.capacity() / 4 {
			events.shrink_to(events.len() * 2);
		}
	}

	/// An empty ring.
	#[must_use]
	pub fn new() -> Self {
		Self::default()
	}

	pub(super) fn managed(process: Arc<Semaphore>) -> Self {
		Self::with_limit(process, MANAGED_BYTES)
	}

	fn with_limit(process: Arc<Semaphore>, limit: usize) -> Self {
		Self {
			budget: Some(Budget {
				limit,
				local: Arc::new(Semaphore::new(limit)),
				process,
			}),
			..Self::default()
		}
	}

	/// Appends the batch's stored events, oldest first, after its commit.
	pub fn append(&self, rows: &[&Row]) {
		let now = leptoskit_db::now();
		self.append_received(rows.iter().map(|row| (*row, now)));
	}

	/// Assign the sequence before checking retention or capacity so readers
	/// can detect every gap, including a delayed append after a sweep.
	pub(super) fn append_received<'a>(&self, rows: impl Iterator<Item = (&'a Row, Timestamp)>) {
		let mut ring = self
			.events
			.lock()
			.unwrap_or_else(std::sync::PoisonError::into_inner);

		for (row, received) in rows {
			let seq = ring.next_seq.max(1);
			ring.next_seq = seq + 1;

			if ring
				.expired_through
				.is_some_and(|cutoff| received <= cutoff)
			{
				continue;
			}

			let timestamp = super::persons::stamp(row.timestamp);
			let session_id = row.session_id.map(|id| id.to_string());

			let properties = match &self.budget {
				Some(budget) => {
					let bytes = size_of::<Entry>()
						+ row.name.len() + row.distinct_id.len()
						+ timestamp.len() + session_id.as_ref().map_or(0, String::len)
						+ row.properties.len();
					budget.retain(&mut ring.events, bytes, &row.properties)
				}
				None => Some(Properties::Parsed(
					serde_json::from_str(&row.properties).unwrap_or_default(),
				)),
			};

			let Some(properties) = properties else {
				continue;
			};

			if ring.events.len() == CAPACITY {
				ring.events.pop_front();
			}

			ring.events.push_back(Entry {
				received,
				seq,
				name: row.name.clone(),
				distinct_id: row.distinct_id.clone(),
				timestamp,
				session_id,
				properties,
			});
		}

		self.trim_storage(&mut ring.events);
	}

	/// The events after `after`, oldest first, and the sequence the ring
	/// has reached. `missed` reports any gap since the cursor, including
	/// expired entries in the middle of the ring.
	#[must_use]
	pub fn since(&self, after: u64) -> (Vec<TailEvent>, u64, bool) {
		let ring = self
			.events
			.lock()
			.unwrap_or_else(std::sync::PoisonError::into_inner);
		let latest = ring.next_seq.saturating_sub(1);
		let events: Vec<TailEvent> = ring
			.events
			.iter()
			.filter(|event| event.seq > after)
			.map(Entry::event)
			.collect();
		let missed = latest.saturating_sub(after) > events.len() as u64;
		(events, latest, missed)
	}

	/// How many events the ring holds whose timestamp is within `window`
	/// of `now`, matching `name` and `distinct_id` when set: the matched
	/// rate a tail shows beside the events.
	#[must_use]
	pub fn rate(
		&self,
		name: Option<&str>,
		distinct_id: Option<&str>,
		now: Timestamp,
		window: chrono::TimeDelta,
	) -> u64 {
		let from = now - window;
		let ring = self
			.events
			.lock()
			.unwrap_or_else(std::sync::PoisonError::into_inner);
		ring.events
			.iter()
			.filter(|event| {
				name.is_none_or(|name| event.name == name)
					&& distinct_id.is_none_or(|id| event.distinct_id == id)
			})
			.filter_map(|event| super::persons::parse_stamp(&event.timestamp))
			.filter(|at| *at >= from)
			.count() as u64
	}
}

#[cfg(feature = "service")]
impl Budget {
	/// Reclaim only this ring's oldest entries. Skip an oversized event
	/// without evicting anything. The writer has already committed the row.
	fn retain(&self, events: &mut VecDeque<Entry>, bytes: usize, json: &str) -> Option<Properties> {
		if bytes > self.limit {
			return None;
		}

		let bytes = u32::try_from(bytes).ok()?;

		loop {
			if let Ok(local) = Arc::clone(&self.local).try_acquire_many_owned(bytes)
				&& let Ok(process) = Arc::clone(&self.process).try_acquire_many_owned(bytes)
			{
				return Some(Properties::Managed {
					json: json.into(),
					_local: local,
					_process: process,
				});
			}

			events.pop_front()?;
		}
	}
}

#[cfg(all(test, feature = "service"))]
mod tests {
	use std::sync::Arc;
	use std::sync::atomic::AtomicU8;
	use std::sync::atomic::Ordering;

	use tokio::sync::Semaphore;

	use super::super::accept::Row;
	use super::Tail;
	use crate::wire;

	fn row(name: &str, distinct_id: &str, millis: i64) -> Row {
		static NEXT: AtomicU8 = AtomicU8::new(1);
		Row {
			uuid: uuid::Uuid::from_bytes(wire::uuid_v7(
				millis,
				[NEXT.fetch_add(1, Ordering::Relaxed); 10],
			)),
			name: name.into(),
			distinct_id: distinct_id.into(),
			session_id: None,
			context_id: 0,
			timestamp: leptoskit_db::Timestamp::from_timestamp_millis(millis).expect("millis"),
			properties: r#"{"plan":"pro"}"#.into(),
			source: crate::service::Source::Client,
		}
	}

	#[test]
	fn managed_sweeps_reclaim_sparse_and_empty_ring_storage() {
		let event = row("view", "visitor", 1_000);
		let cutoff = event.timestamp;
		let fresh = cutoff + chrono::TimeDelta::seconds(1);
		let process = Arc::new(Semaphore::new(super::MANAGED_BYTES));
		let tail = Tail::managed(Arc::clone(&process));
		let slots = || tail.events.lock().unwrap().events.capacity();

		tail.append_received([(&event, fresh)].into_iter());
		let one_event_available = process.available_permits();
		tail.append_received(std::iter::repeat_n((&event, cutoff), 63));
		let peak = slots();
		assert!(process.available_permits() < one_event_available);

		tail.expire(cutoff);
		let sparse = slots();
		let (events, latest, missed) = tail.since(0);
		assert_eq!((events.len(), latest, missed), (1, 64, true));
		assert_eq!(events[0].seq, 1);
		assert_eq!(events[0].properties["plan"], "pro");
		assert_eq!(process.available_permits(), one_event_available);

		tail.expire(fresh);
		assert_eq!(tail.since(0), (vec![], 64, true));
		assert_eq!(process.available_permits(), super::MANAGED_BYTES);
		assert_eq!(slots(), 0);
		assert!(
			sparse <= peak / 2,
			"sparse ring kept {sparse} of {peak} slots"
		);
	}

	#[test]
	fn managed_byte_eviction_reclaims_slots_at_the_end_of_the_batch() {
		const LIMIT: usize = 32 << 10;
		let process = Arc::new(Semaphore::new(LIMIT));
		let tail = Tail::with_limit(Arc::clone(&process), LIMIT);
		let slots = || tail.events.lock().unwrap().events.capacity();

		let small = row("view", "visitor", 1_000);
		tail.append(&[&small]);
		let remaining = process.available_permits();
		tail.append(&[&small; 63]);
		let peak = slots();

		// The larger event needs the entire budget, including the first event's charge.
		let mut large = small.clone();
		large.properties.push_str(&" ".repeat(remaining));
		tail.append(&[&large]);

		let (events, latest, missed) = tail.since(0);
		assert_eq!((events.len(), latest, missed), (1, 65, true));
		assert_eq!(events[0].seq, 65);
		assert_eq!(events[0].properties["plan"], "pro");
		assert_eq!(process.available_permits(), 0);

		let sparse = slots();
		assert!(sparse <= peak / 2, "eviction kept {sparse} of {peak} slots");
		drop(tail);
		assert_eq!(process.available_permits(), LIMIT);
	}

	#[test]
	fn managed_rings_evict_only_their_own_events_and_release_space_on_expiry_and_drop() {
		let now = leptoskit_db::now();
		let cutoff = now - chrono::TimeDelta::days(1);
		let a = row("opened", "alice", now.timestamp_millis());
		let b = row("closed", "bravo", now.timestamp_millis());
		let bytes = size_of::<super::Entry>()
			+ a.name.len()
			+ a.distinct_id.len()
			+ crate::service::persons::stamp(a.timestamp).len()
			+ a.properties.len();
		let process = Arc::new(Semaphore::new(2 * bytes));
		let first = Tail::with_limit(Arc::clone(&process), bytes);
		let second = Tail::with_limit(Arc::clone(&process), 2 * bytes);

		first.append(&[&a, &a]);
		assert_eq!(process.available_permits(), bytes);
		assert_eq!(first.since(0).0[0].seq, 2);

		second.append_received([(&b, cutoff), (&b, now)].into_iter());
		assert_eq!(process.available_permits(), 0);
		let (events, latest, missed) = second.since(0);
		assert_eq!((events.len(), latest, missed), (1, 2, true));
		assert_eq!(events[0].seq, 2);
		assert_eq!(events[0].properties["plan"], "pro");
		assert_eq!(events[0].distinct_id, "bravo");
		assert_eq!(first.since(1).0[0].distinct_id, "alice");

		let window = chrono::TimeDelta::seconds(1);
		assert_eq!(second.rate(Some("closed"), Some("bravo"), now, window), 1);
		assert_eq!(second.rate(Some("opened"), None, now, window), 0);
		assert_eq!(second.rate(None, Some("alice"), now, window), 0);

		let third = Tail::managed(Arc::clone(&process));
		third.append(&[&a]);
		assert_eq!(third.since(0), (vec![], 1, true));

		second.expire(now);
		second.expire(cutoff);
		second.append_received([(&b, now)].into_iter());
		assert_eq!(second.since(2), (vec![], 3, true));
		assert_eq!(process.available_permits(), bytes);

		third.append(&[&a]);
		assert_eq!(third.since(1).0[0].seq, 2);
		assert!(!third.since(1).2);

		drop(first);
		drop(third);
		assert_eq!(process.available_permits(), 2 * bytes);
	}

	#[test]
	fn oversized_payload_leaves_a_gap_between_retained_events_only_when_managed() {
		let small = row("opened", "visitor", 1_000);
		let mut large = small.clone();
		large.properties = format!(r#"{{"items":[{}0]}}"#, "0,".repeat(1024));
		let managed = Tail::with_limit(Arc::new(Semaphore::new(4096)), 1024);
		let hosted = Tail::new();

		for tail in [&managed, &hosted] {
			tail.append(&[&small, &large, &small]);
		}

		let (events, latest, missed) = managed.since(0);
		assert_eq!((latest, missed), (3, true));
		assert_eq!(
			events.iter().map(|event| event.seq).collect::<Vec<_>>(),
			[1, 3]
		);
		assert!(managed.since(1).2);
		assert!(!managed.since(2).2);

		let (all, latest, missed) = hosted.since(0);
		assert_eq!((all.len(), latest, missed), (3, 3, false));
		assert_eq!(all[1].properties["items"].as_array().unwrap().len(), 1025);
		assert_eq!(events, [all[0].clone(), all[2].clone()]);
	}

	#[test]
	fn count_eviction_releases_bytes_even_with_room_in_the_budget() {
		let event = row("view", "visitor", 1_000);
		let process = Arc::new(Semaphore::new(super::MANAGED_BYTES));
		let tail = Tail::managed(Arc::clone(&process));
		tail.append(&vec![&event; super::CAPACITY]);
		let available = process.available_permits();
		assert!(available > 0);

		tail.append(&[&event]);
		assert_eq!(process.available_permits(), available);
		let (events, latest, missed) = tail.since(0);
		assert_eq!(events.len(), 10_000);
		assert_eq!((events[0].seq, latest, missed), (2, 10_001, true));
	}

	#[test]
	fn the_ring_holds_what_came_after_a_sequence() {
		let tail = Tail::new();
		let base = leptoskit_db::now().timestamp_millis();
		let rows: Vec<Row> = (0..3)
			.map(|n| row("signed_up", "user-1", base + n * 1_000))
			.collect();
		let refs: Vec<&Row> = rows.iter().collect();
		tail.append(&refs);

		let (all, latest, missed) = tail.since(0);
		assert_eq!(all.len(), 3);
		assert_eq!(latest, 3);
		assert!(!missed);
		assert_eq!(all[2].seq, 3);

		let (after_two, latest, missed) = tail.since(2);
		assert_eq!(after_two.len(), 1);
		assert_eq!(after_two[0].seq, 3);
		assert_eq!(latest, 3);
		assert!(!missed);

		// A sequence the ring no longer holds: everything from 0 is gone,
		// so the reader missed events and is told.
		tail.append(&refs);
		tail.append(&refs);
		let (events, _latest, missed) = tail.since(0);
		assert_eq!(events.len(), 9);
		assert!(!missed, "the oldest event is still there");
	}

	#[test]
	fn a_late_append_cannot_restore_a_swept_event_or_reuse_its_sequence() {
		let tail = Tail::new();
		let now = leptoskit_db::now();
		let cutoff = now - chrono::TimeDelta::days(7);
		let event = row("opened", "visitor", now.timestamp_millis());
		tail.expire(cutoff);
		tail.append_received([(&event, cutoff)].into_iter());
		assert_eq!(tail.since(0), (vec![], 1, true));
		tail.append_received([(&event, now)].into_iter());
		let (events, latest, missed) = tail.since(1);
		assert_eq!(events.len(), 1);
		assert_eq!(events[0].seq, 2);
		assert_eq!(latest, 2);
		assert!(!missed);
	}

	#[test]
	fn the_rate_counts_what_matched_within_the_window() {
		let tail = Tail::new();
		let now = leptoskit_db::now();
		let base = now.timestamp_millis();
		let mut rows = vec![
			row("signed_up", "user-1", base - 10_000),
			row("paid", "user-2", base - 500),
		];
		rows.push(row("signed_up", "user-1", base - 100));
		let refs: Vec<&Row> = rows.iter().collect();
		tail.append(&refs);

		assert_eq!(tail.rate(None, None, now, chrono::TimeDelta::seconds(2)), 2);
		assert_eq!(
			tail.rate(Some("signed_up"), None, now, chrono::TimeDelta::seconds(2)),
			1
		);
		assert_eq!(
			tail.rate(None, Some("user-1"), now, chrono::TimeDelta::seconds(2)),
			1
		);
		assert_eq!(
			tail.rate(None, None, now, chrono::TimeDelta::seconds(60)),
			3
		);
	}
}
