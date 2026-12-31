//! One managed project's service. The host supplies an isolated database,
//! app identity and a fresh authorization decision, never a request field.

use std::num::NonZeroU16;
use std::sync::Arc;
use std::sync::Weak;
use std::time::Duration;

use chrono::TimeDelta;
use futures::future::BoxFuture;
use leptoskit_axum::axum::Router;
use leptoskit_axum::axum::extract::Request;
use leptoskit_axum::axum::http::StatusCode;
use leptoskit_axum::axum::middleware;
use leptoskit_axum::axum::response::Response;
use leptoskit_db::Db;
use leptoskit_db::DbError;
use leptoskit_db::Read as _;
use leptoskit_db::Statement;
use leptoskit_db::Timestamp;
use leptoskit_db::Tx;
use leptoskit_db::Value;
use leptoskit_rpc as rpc;
use uuid::Uuid;

use super::IngestConfig;
use super::crash_store::run;
use super::serve;
use super::tail::Tail;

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
) -> Result<Option<&Admission>, Response> {
	let admission = parts.extensions.get::<Admission>();

	if let Some(admission) = admission
		&& admission.check().await.is_err()
	{
		return Err(serve::error_response(
			StatusCode::FORBIDDEN,
			"collection policy changed",
		));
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

	pub(super) fn start_cleanup(&self, db: Db, tail: Weak<Tail>) {
		let source = self.clone();
		tokio::spawn(source.cleanup(db, tail));
	}

	async fn cleanup(self, db: Db, tail: Weak<Tail>) {
		let mut hours = tokio::time::interval(Duration::from_hours(1));
		hours.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

		loop {
			hours.tick().await;
			let Some(tail) = tail.upgrade() else { break };

			if let Err(error) = self.sweep(&db, &tail, leptoskit_db::now()).await {
				eprintln!("deleting expired analytics failed: {error}");
			}
		}
	}

	/// Every replica owns a separate cache. Expire it even when a peer
	/// already pruned the database or durable cleanup fails.
	async fn sweep(&self, db: &Db, tail: &Tail, now: Timestamp) -> rpc::Result<u64> {
		let days = (self.read)().await?.retention_days;
		tail.expire(now - TimeDelta::days(days.get().into()));
		Ok(prune(db, now, days).await?)
	}
}

/// Like [`super::routes_with`], for a dedicated managed database. Runs
/// retention on startup and hourly, including when collection is off.
/// Managed projects keep identity and group data only in expiring events.
pub fn routes(
	db: Db,
	origin: Option<&str>,
	config: IngestConfig,
	callers: impl rpc::server::Identify,
	policy: Source,
) -> (Router, rpc::server::Live) {
	serve::build(db, origin, config, callers, Some(policy))
}

/// Remove expired usage data from a managed database. Receipt time is
/// trusted even if the device clock is wrong. Discard visits touching an
/// expired event so an entry page or referrer cannot outlive its source.
/// A legacy metric has no trustworthy receipt time. Its first managed sweep removes it.
///
/// # Errors
/// Returns the database error if the transaction cannot commit.
pub async fn prune(db: &Db, now: Timestamp, days: NonZeroU16) -> leptoskit_db::Result<u64> {
	let cutoff = Value::Timestamp(now - TimeDelta::days(days.get().into()));
	let tx = db.begin().await?;
	run(
		&tx,
		"DELETE FROM sessions WHERE id IN (SELECT session_id FROM events WHERE received_at <= ?1)",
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

	Ok(removed)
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
	use crate::service::accept;

	#[tokio::test]
	async fn idle_replicas_expire_their_own_tail_when_a_disabled_project_shortens_retention() {
		let db = leptoskit_db::testing::sqlite_migrated(MIGRATIONS).await;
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
		}

		assert_eq!(usage(&db).await.unwrap(), 6);
	}
}
