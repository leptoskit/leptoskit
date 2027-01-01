//! One managed project's service. The host supplies an isolated database,
//! app identity and a fresh authorization decision, never a request field.

use std::num::NonZeroU16;
use std::sync::Arc;
use std::sync::LazyLock;
use std::time::Duration;
use std::time::Instant;

use chrono::TimeDelta;
use futures::future::BoxFuture;
use leptoskit_axum::axum::Router;
use leptoskit_axum::axum::extract::Request;
use leptoskit_axum::axum::http::StatusCode;
use leptoskit_axum::axum::middleware;
use leptoskit_axum::axum::response::Response;
use leptoskit_db::Column as _;
use leptoskit_db::Db;
use leptoskit_db::DbError;
use leptoskit_db::Dialect;
use leptoskit_db::Read as _;
use leptoskit_db::Statement;
use leptoskit_db::Timestamp;
use leptoskit_db::Tx;
use leptoskit_db::Value;
use leptoskit_rpc as rpc;
use tokio::sync::Semaphore;
use uuid::Uuid;

use super::IngestConfig;
use super::crash_store::run;
use super::ingest::ManagedCaches;
use super::serve;
use super::tail::Tail;

mod http;
pub(super) use http::HttpCapacity;

/// Only capacity is shared across projects. Each writer owns its queue and ring.
pub(super) struct Budgets {
	pub(super) queue: Arc<Semaphore>,
	pub(super) tail: Arc<Semaphore>,
}

impl Budgets {
	fn new(queue: usize, tail: usize) -> Self {
		Self {
			queue: Arc::new(Semaphore::new(queue)),
			tail: Arc::new(Semaphore::new(tail)),
		}
	}
}

pub(super) static PROCESS: LazyLock<Budgets> = LazyLock::new(|| Budgets::new(64 << 20, 32 << 20));

/// Effective permissions, after owner confirmation and project opt-outs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Policy {
	pub project: Uuid,
	pub owner: Uuid,
	/// Advances on every policy change and transfer, even if flags return to their old values.
	pub revision: i64,
	pub analytics: bool,
	pub crashes: bool,
	pub retention_days: NonZeroU16,
}

type Lookup<T> = Arc<dyn Fn() -> BoxFuture<'static, rpc::Result<T>> + Send + Sync>;

/// Trusted control-plane binding for one isolated database.
#[derive(Clone)]
pub struct Source {
	read: Lookup<Policy>,
	lock: Lookup<(Policy, Tx)>,
}

/// The request's pre-body snapshot travels with queued work, even after the caller leaves.
#[derive(Clone)]
pub(super) struct Admission {
	pub(super) policy: Policy,
	source: Source,
}

impl Admission {
	async fn check(&self) -> rpc::Result<()> {
		if (self.source.read)().await? != self.policy {
			return Err(rpc::Error::forbidden("collection policy changed"));
		}

		Ok(())
	}

	pub(super) async fn analytics(&self) -> rpc::Result<()> {
		if !self.policy.analytics {
			return Err(rpc::Error::forbidden("usage analytics is off"));
		}

		self.check().await
	}
}

/// Non-RPC handlers call this once they have the complete body.
pub(super) async fn after_body(
	parts: &leptoskit_axum::axum::http::request::Parts,
) -> Result<Option<&Admission>, Box<Response>> {
	let admission = parts.extensions.get::<Admission>();

	if let Some(admission) = admission
		&& admission.check().await.is_err()
	{
		return Err(Box::new(serve::error_response(
			StatusCode::FORBIDDEN,
			"collection policy changed",
		)));
	}

	Ok(admission)
}

/// Stage writes in the isolated database first. Only the final check and commit
/// run under the project's policy lock. A disconnected HTTP caller must not
/// drop the lock while the database driver is still completing COMMIT.
pub(super) async fn commit(tx: Tx, admission: Option<&Admission>) -> leptoskit_db::Result<()> {
	let Some(admission) = admission.cloned() else {
		return tx.commit().await;
	};

	tokio::spawn(async move {
		let (current, guard) = (admission.source.lock)()
			.await
			.map_err(|_| DbError::Query("collection policy unavailable".into()))?;

		let result = if current == admission.policy {
			tx.commit().await
		} else {
			tx.rollback().await?;
			Err(DbError::Forbidden {
				table: "projects".into(),
				message: "collection policy changed".into(),
			})
		};

		// Finish the read-only guard explicitly so PostgreSQL can reuse its connection.
		guard.rollback().await?;
		result
	})
	.await
	.map_err(|_| DbError::Query("collection commit interrupted".into()))?
}

impl Source {
	/// `read` returns the current project without taking a write lock.
	/// `lock` must read it under a transaction that prevents updates or
	/// deletion across replicas until the returned transaction is dropped.
	pub fn new<R, L>(
		read: impl Fn() -> R + Send + Sync + 'static,
		lock: impl Fn() -> L + Send + Sync + 'static,
	) -> Self
	where
		R: Future<Output = rpc::Result<Policy>> + Send + 'static,
		L: Future<Output = rpc::Result<(Policy, Tx)>> + Send + 'static,
	{
		Self {
			read: Arc::new(move || Box::pin(read())),
			lock: Arc::new(move || Box::pin(lock())),
		}
	}

	pub(super) async fn admit(&self) -> rpc::Result<Admission> {
		Ok(Admission {
			policy: (self.read)().await?,
			source: self.clone(),
		})
	}

	/// Apply to the complete route group, including crash build names and
	/// OTLP. JSON and batched RPC calls check inside their operations.
	pub(super) fn guard(&self, router: Router, enabled: fn(Policy) -> bool) -> Router {
		let source = self.clone();
		router.route_layer(middleware::from_fn(move |req, next| {
			source.clone().dispatch(req, next, enabled)
		}))
	}

	async fn dispatch(
		self,
		mut req: Request,
		next: middleware::Next,
		enabled: fn(Policy) -> bool,
	) -> Response {
		match self.admit().await {
			Ok(admission) if enabled(admission.policy) => {
				req.extensions_mut().insert(admission);
				next.run(req).await
			}
			Ok(_) => serve::error_response(StatusCode::FORBIDDEN, "collection is off"),
			Err(_) => serve::error_response(
				StatusCode::SERVICE_UNAVAILABLE,
				"collection policy unavailable",
			),
		}
	}

	pub(super) fn start_cleanup(&self, db: Db, caches: ManagedCaches) {
		let source = self.clone();
		tokio::spawn(source.cleanup(db, caches));
	}

	async fn cleanup(self, db: Db, caches: ManagedCaches) {
		let mut hours = tokio::time::interval(Duration::from_hours(1));
		hours.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

		loop {
			hours.tick().await;
			let Some(tail) = caches.tick(Instant::now()) else {
				break;
			};

			if let Err(error) = self.sweep(&db, &tail, leptoskit_db::now()).await {
				eprintln!("deleting expired analytics failed: {error}");
			}
		}
	}

	/// Every replica owns a separate cache. Expire it even when a peer
	/// already pruned the database or durable cleanup fails.
	async fn sweep(&self, db: &Db, tail: &Tail, now: Timestamp) -> rpc::Result<u64> {
		let days = (self.read)().await?.retention_days;
		let requested = now - TimeDelta::days(days.get().into());
		let result = prune_through(db, requested).await;
		tail.expire(result.as_ref().map_or(requested, |&(_, cutoff)| cutoff));
		Ok(result?.0)
	}
}

/// Like [`super::routes_with`], for a dedicated managed database. Runs
/// retention on startup and hourly, including when collection is off.
/// Managed projects keep identity and group data only in expiring events.
///
/// Each collector instance for an environment admits 200 events per second
/// with a burst of 2,000 across JSON and binary batches, including server
/// events. Replicas have independent budgets. Disabling per-visitor limits
/// leaves this budget in place. Queued and in-flight event batches share
/// 64 MiB per process, capped at 4 MiB per collector or its smaller configured
/// limit. Live tails share a separate 32 MiB, up to 4 MiB and 10,000 events
/// each. These budgets account for event payloads, not total process memory.
///
/// Finite HTTP requests share 8 slots per process, up to 2 per collector.
/// Crash reports have another 8 and 2, and function names have 2 and 1.
/// Excess requests receive a retry response before the body is read.
/// WebSocket and server-sent event sessions share a separate limit of 32
/// per process and 4 per collector, including routers built from the returned
/// live server. Posting frames to an open event stream takes one of 8 slots
/// per process, up to 2 per collector, and works while every session is open.
pub fn routes(
	db: Db,
	origin: Option<&str>,
	config: IngestConfig,
	callers: impl rpc::server::Identify,
	policy: Source,
) -> (Router, rpc::server::Live) {
	static HTTP: LazyLock<HttpCapacity> = LazyLock::new(HttpCapacity::new);
	serve::build(db, origin, config, callers, Some((policy, &HTTP)))
}

/// SQLite transactions already begin IMMEDIATE. On PostgreSQL, writers
/// share the row until commit. A sweep must wait for all of them before
/// deleting anything, and later writers see its committed cutoff.
#[derive(Clone, Copy)]
pub(super) enum RetentionLock {
	Writer,
	Sweep,
}

pub(super) async fn lock_retention(
	tx: &Tx,
	mode: RetentionLock,
) -> leptoskit_db::Result<Option<Timestamp>> {
	let lock = match (tx.dialect(), mode) {
		(Dialect::Sqlite, _) => "",
		(Dialect::Postgres, RetentionLock::Writer) => " FOR SHARE",
		(Dialect::Postgres, RetentionLock::Sweep) => " FOR UPDATE",
	};
	let rows = tx
		.fetch(Statement::new(
			format!("SELECT expired_through FROM analytics_retention WHERE id = 1{lock}"),
			vec![],
		))
		.await?;
	let value = rows
		.into_iter()
		.flatten()
		.next()
		.ok_or_else(|| DbError::Query("missing analytics retention row".into()))?;
	Ok(Option::<Timestamp>::from_value(value)?)
}

/// Remove expired usage data from a managed database. Receipt time is
/// trusted even if the device clock is wrong. Discard visits touching an
/// expired event so an entry page or referrer cannot outlive its source.
/// A legacy metric has no trustworthy receipt time. Its first managed sweep removes it.
///
/// # Errors
/// Returns the database error if the transaction cannot commit.
pub async fn prune(db: &Db, now: Timestamp, days: NonZeroU16) -> leptoskit_db::Result<u64> {
	Ok(prune_through(db, now - TimeDelta::days(days.get().into()))
		.await?
		.0)
}

async fn prune_through(db: &Db, requested: Timestamp) -> leptoskit_db::Result<(u64, Timestamp)> {
	let tx = db.begin().await?;
	let previous = lock_retention(&tx, RetentionLock::Sweep).await?;
	let through = previous.map_or(requested, |old| old.max(requested));
	let cutoff = Value::Timestamp(through);
	if previous != Some(through) {
		run(
			&tx,
			"UPDATE analytics_retention SET expired_through = ?1 WHERE id = 1",
			vec![cutoff.clone()],
		)
		.await?;
	}
	// Also repair orphaned visits left by sweeps before the retention lock.
	run(
		&tx,
		"DELETE FROM sessions WHERE id IN (SELECT session_id FROM events WHERE received_at <= ?1)
		 OR NOT EXISTS (SELECT 1 FROM events WHERE session_id = sessions.id)",
		vec![cutoff.clone()],
	)
	.await?;
	let removed = run(
		&tx,
		"DELETE FROM events WHERE received_at <= ?1",
		vec![cutoff.clone()],
	)
	.await?;
	run(
		&tx,
		"DELETE FROM contexts WHERE first_seen <= ?1 AND id NOT IN (SELECT context_id FROM events)",
		vec![cutoff.clone()],
	)
	.await?;
	run(
		&tx,
		"DELETE FROM apm_windows WHERE received_at IS NULL OR received_at <= ?1",
		vec![cutoff.clone()],
	)
	.await?;
	run(
		&tx,
		"DELETE FROM ingestion_warnings WHERE \"at\" <= ?1 AND reason <> 'crashes_rate_limited'",
		vec![cutoff],
	)
	.await?;
	tx.commit().await?;

	Ok((removed, through))
}

/// Cumulative usage events for one project. The writer increments the
/// catalogue in the event transaction only for newly inserted UUIDs.
/// No crash reports, rejected rows or billing exports enter this meter.
///
/// # Errors
/// Returns a database error if the counters cannot be read.
pub async fn usage(db: &Db) -> leptoskit_db::Result<i64> {
	let rows = db
		.fetch(Statement::new(
			"SELECT CAST(COALESCE(SUM(volume), 0) AS BIGINT) FROM event_definitions",
			vec![],
		))
		.await?;

	match rows.first().and_then(|row| row.first()) {
		Some(Value::Int(total)) => Ok(*total),
		_ => Err(DbError::Query("invalid event counter".into())),
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::service::Ingest;
	use crate::service::JsonBatch;
	use crate::service::JsonEvent;
	use crate::service::MIGRATIONS;
	use crate::service::Rate;
	use crate::service::accept;

	mod budgets;
	mod http;
	#[cfg(feature = "postgres")]
	mod postgres;

	async fn project() -> (Source, tokio::sync::watch::Sender<Policy>) {
		let control = Db::connect("sqlite::memory:").await.unwrap();
		let (settings, current) = tokio::sync::watch::channel(Policy {
			project: Uuid::from_u128(1),
			owner: Uuid::from_u128(2),
			revision: 1,
			analytics: true,
			crashes: false,
			retention_days: NonZeroU16::new(90).unwrap(),
		});
		let read = move || {
			let policy = *current.borrow();
			async move { Ok(policy) }
		};
		let source = Source::new(read.clone(), move || {
			let db = control.clone();
			let read = read.clone();
			async move {
				let tx = db.begin().await?;
				Ok((read().await?, tx))
			}
		});
		(source, settings)
	}

	fn page(received: Timestamp, session: u128) -> accept::Accepted {
		let batch = JsonBatch {
			batch: vec![JsonEvent {
				event: "$pageview".into(),
				distinct_id: "visitor".into(),
				session_id: Some(Uuid::from_u128(session)),
				properties: [
					("$lk_route".into(), "/first".into()),
					("$browser".into(), "Test".into()),
				]
				.into_iter()
				.collect(),
				..Default::default()
			}],
			..Default::default()
		};
		accept::json_batch(batch, received, accept::Source::Http)
	}

	#[tokio::test]
	async fn rejected_batches_skip_the_writer_even_with_warnings_and_contexts() {
		let db = leptoskit_db::testing::sqlite_migrated(MIGRATIONS).await;
		let (source, _settings) = project().await;
		let admission = source.admit().await.unwrap();
		let config = IngestConfig {
			per_distinct_id: Some(Rate {
				per_second: 0.0,
				burst: 0.0,
			}),
			queue_rows: 0,
			..Default::default()
		};
		let writer = Ingest::start_writer(db.clone(), config, true);
		let limiter = writer.managed_caches().limiter.upgrade().unwrap();
		let now = leptoskit_db::now();

		for i in 0..100 {
			let mut batch = page(now, i);
			batch.rows[0].distinct_id = i.to_string();
			batch.clamped = 1;
			batch.refused.push(accept::Refused {
				index: 1,
				reason: "invalid_name".into(),
			});
			let result = writer
				.submit_with(batch, now, Some(&admission))
				.await
				.unwrap();
			assert_eq!(
				(result.stored, result.duplicates, result.rate_limited),
				(0, 0, 1)
			);
		}

		let mut invalid = page(now, 1);
		invalid.rows.clear();
		invalid.refused.push(accept::Refused {
			index: 0,
			reason: "invalid_name".into(),
		});
		let result = writer
			.submit_with(invalid, now, Some(&admission))
			.await
			.unwrap();
		assert_eq!(result.rate_limited, 0);
		assert_eq!(limiter.bucket_count(), 0);
		assert_eq!(usage(&db).await.unwrap(), 0);
	}

	#[tokio::test]
	async fn managed_queue_caps_bytes_and_honors_smaller_budgets() {
		use crate::service::IngestError;

		let db = leptoskit_db::testing::sqlite_migrated(MIGRATIONS).await;
		let (source, _settings) = project().await;
		let admission = source.admit().await.unwrap();
		let now = leptoskit_db::now();
		const MIB: usize = 1024 * 1024;

		for (managed, configured, limit) in [
			(true, IngestConfig::default().queue_bytes, 4 * MIB),
			(true, 1_500, 1_500),
			(false, 5 * MIB, 5 * MIB),
		] {
			let config = IngestConfig {
				queue_bytes: configured,
				..Default::default()
			};
			let writer = Ingest::start_writer(db.clone(), config, managed);
			let permit = managed.then_some(&admission);

			let mut batch = page(now, limit as u128);
			let padding = limit - batch.bytes();
			batch.rows[0].properties.push_str(&" ".repeat(padding + 1));
			assert!(matches!(
				writer.submit_with(batch, now, permit).await,
				Err(IngestError::Full)
			));
			assert_eq!(writer.queued_rows(), 0);

			let mut fits = page(now, limit as u128);
			fits.rows[0].properties.push_str(&" ".repeat(padding));
			assert_eq!(
				writer.submit_with(fits, now, permit).await.unwrap().stored,
				1
			);
		}
	}

	#[tokio::test]
	async fn disabled_project_expires_a_rejected_visitors_bucket_without_new_traffic() {
		let db = leptoskit_db::testing::sqlite_migrated(MIGRATIONS).await;
		let (source, settings) = project().await;
		let admission = source.admit().await.unwrap();
		let writer = Ingest::start_writer(db.clone(), IngestConfig::default(), true);
		let caches = writer.managed_caches();
		let now = leptoskit_db::now();

		// The request was admitted before the owner disabled analytics. Its
		// bucket is charged, but the final policy check rolls back the event.
		settings.send_modify(|policy| {
			policy.analytics = false;
			policy.revision += 1;
		});
		let error = writer
			.submit_with(page(now, 1), now, Some(&admission))
			.await
			.unwrap_err();
		assert!(error.to_string().contains("collection policy changed"));
		assert_eq!(usage(&db).await.unwrap(), 0);
		assert_eq!(caches.limiter.upgrade().unwrap().bucket_count(), 1);

		let tail = caches
			.tick(Instant::now() + Duration::from_hours(1))
			.unwrap();
		assert_eq!(source.sweep(&db, &tail, now).await.unwrap(), 0);
		assert_eq!(caches.limiter.upgrade().unwrap().bucket_count(), 0);
		drop(writer);
		assert!(caches.limiter.upgrade().is_none());
	}

	#[tokio::test]
	async fn idle_replicas_honor_a_shorter_committed_cutoff_after_retention_is_restored() {
		let db = leptoskit_db::testing::sqlite_migrated(MIGRATIONS).await;
		let (source, settings) = project().await;
		let now = leptoskit_db::now();
		let cutoff = now - TimeDelta::days(7);
		let admission = source.admit().await.unwrap();
		let replica = || Ingest::start_writer(db.clone(), IngestConfig::default(), true);
		let first = replica();
		let second = replica();

		for writer in [&first, &second] {
			// Receipt order can differ from arrival in the writer. The device
			// reports the same old timestamp for every event.
			let send = |name: &str, received| {
				let batch = JsonBatch {
					batch: vec![JsonEvent {
						event: name.into(),
						distinct_id: "guest".into(),
						timestamp: Some((now - TimeDelta::days(30)).to_rfc3339()),
						..Default::default()
					}],
					..Default::default()
				};
				let accepted = accept::json_batch(batch, received, accept::Source::Http);
				writer.submit_with(accepted, received, Some(&admission))
			};

			let (one, two, three) = tokio::join!(biased;
				send("fresh", now), send("expired", cutoff), send("new", now)
			);
			for result in [one, two, three] {
				assert_eq!(result.unwrap().stored, 1);
			}
			assert_eq!(source.sweep(&db, &writer.tail(), now).await.unwrap(), 0);
			assert_eq!(writer.tail().since(0).0.len(), 3);
		}

		settings.send_modify(|policy| {
			policy.analytics = false;
			policy.revision += 1;
			policy.retention_days = NonZeroU16::new(7).unwrap();
		});
		assert_eq!(source.sweep(&db, &first.tail(), now).await.unwrap(), 2);
		assert_eq!(second.tail().since(0).0.len(), 3);
		settings.send_modify(|policy| {
			policy.revision += 1;
			policy.retention_days = NonZeroU16::new(90).unwrap();
		});
		assert_eq!(source.sweep(&db, &second.tail(), now).await.unwrap(), 0);

		for writer in [first, second] {
			let tail = writer.tail();
			let (events, latest, missed) = tail.since(0);
			assert_eq!(latest, 3);
			assert!(missed);
			assert_eq!(
				events.iter().map(|event| event.seq).collect::<Vec<_>>(),
				[1, 3]
			);
			assert!(!tail.since(2).2);
			assert_eq!(tail.rate(None, None, now, TimeDelta::days(31)), 2);

			// A commit could precede a sweep while its tail append runs later.
			let late = page(cutoff, 1);
			tail.append_received(late.rows.iter().map(|row| (row, cutoff)));
			assert_eq!(tail.since(3), (vec![], 4, true));
		}

		assert_eq!(usage(&db).await.unwrap(), 6);
	}

	#[tokio::test]
	async fn failed_sweep_keeps_the_previous_cutoff_and_legacy_orphans_are_removed() {
		let db = leptoskit_db::testing::sqlite_migrated(MIGRATIONS).await;
		let (source, _settings) = project().await;
		let admission = source.admit().await.unwrap();
		let now = leptoskit_db::now();
		let cutoff = now - TimeDelta::days(7);
		let writer = Ingest::start_writer(db.clone(), IngestConfig::default(), true);
		writer
			.submit_with(page(cutoff, 1), cutoff, Some(&admission))
			.await
			.unwrap();
		db.run_script(
			"DELETE FROM events;
			CREATE TRIGGER abort_cleanup BEFORE DELETE ON contexts
			BEGIN SELECT RAISE(ABORT, 'cleanup failed'); END;",
		)
		.await
		.unwrap();
		assert!(prune_through(&db, now).await.is_err());
		db.run_script("DROP TRIGGER abort_cleanup").await.unwrap();
		let visits = || db.fetch(Statement::new("SELECT id FROM sessions", vec![]));
		assert_eq!(visits().await.unwrap().len(), 1);
		assert_eq!(prune_through(&db, cutoff).await.unwrap(), (0, cutoff));
		assert!(visits().await.unwrap().is_empty());
	}

	#[tokio::test]
	async fn delayed_metrics_cannot_recreate_expired_windows() {
		use crate::service::otlp;

		let db = leptoskit_db::testing::sqlite_migrated(MIGRATIONS).await;
		let (source, _settings) = project().await;
		let admission = source.admit().await.unwrap();
		let cutoff = leptoskit_db::now() - TimeDelta::days(7);
		let windows = otlp::parse(&serde_json::json!({
			"resourceMetrics": [{"scopeMetrics": [{"metrics": [{
				"name": "test", "histogram": {"aggregationTemporality": 1,
				"dataPoints": [{"startTimeUnixNano": 1, "timeUnixNano": 2, "count": 1}]}
			}]}]}]
		}))
		.windows;
		let deliver = || otlp::write_with(&db, &windows, cutoff, Some(&admission));
		assert_eq!(deliver().await.unwrap(), 1);
		prune_through(&db, cutoff).await.unwrap();
		assert_eq!(deliver().await.unwrap(), 0);
		assert!(
			db.fetch(Statement::new("SELECT id FROM apm_windows", vec![]))
				.await
				.unwrap()
				.is_empty()
		);
	}

	#[tokio::test]
	async fn cutoff_migration_and_mixed_receipts() {
		let db = leptoskit_db::testing::sqlite_migrated(MIGRATIONS).await;
		db.rollback(MIGRATIONS, 1).await.unwrap();
		db.migrate(MIGRATIONS).await.unwrap();
		let (source, _settings) = project().await;
		let admission = source.admit().await.unwrap();
		let now = leptoskit_db::now();
		let cutoff = now - TimeDelta::days(7);
		prune_through(&db, cutoff).await.unwrap();
		let writer = Ingest::start_writer(db.clone(), IngestConfig::default(), true);
		let (expired, fresh) = tokio::join!(biased;
			writer.submit_with(page(cutoff, 1), cutoff, Some(&admission)),
			writer.submit_with(page(now, 2), now, Some(&admission))
		);
		assert_eq!(expired.unwrap().stored, 0);
		assert_eq!(fresh.unwrap().stored, 1);
		assert_eq!(usage(&db).await.unwrap(), 1);
		assert_eq!(writer.tail().since(0).0.len(), 1);
		let rows = db
			.fetch(Statement::new(
				"SELECT sessions.id FROM sessions JOIN events ON events.session_id = sessions.id
			 JOIN contexts ON contexts.id = events.context_id WHERE contexts.first_seen = ?1",
				vec![Value::Timestamp(now)],
			))
			.await
			.unwrap();
		assert_eq!(rows.len(), 1);
	}
}
