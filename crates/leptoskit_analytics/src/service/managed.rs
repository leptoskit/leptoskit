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
use leptoskit_db::Read as _;
use leptoskit_db::Statement;
use leptoskit_db::Timestamp;
use leptoskit_db::Value;
use leptoskit_rpc as rpc;

use super::IngestConfig;
use super::crash_store::run;
use super::serve;
use super::tail::Tail;

/// Effective permissions, after owner confirmation and project opt-outs.
#[derive(Clone, Copy, Debug)]
pub struct Policy {
	pub analytics: bool,
	pub crashes: bool,
	pub retention_days: NonZeroU16,
}

#[derive(Clone)]
pub(super) struct Source(Arc<dyn Fn() -> BoxFuture<'static, rpc::Result<Policy>> + Send + Sync>);

impl Source {
	pub(super) async fn analytics(&self) -> rpc::Result<()> {
		if !(self.0)().await?.analytics {
			return Err(rpc::Error::forbidden("usage analytics is off"));
		}

		Ok(())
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
		req: Request,
		next: middleware::Next,
		enabled: fn(Policy) -> bool,
	) -> Response {
		match (self.0)().await {
			Ok(policy) if enabled(policy) => next.run(req).await,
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
			let Ok(policy) = (self.0)().await else {
				eprintln!("analytics retention policy unavailable, retrying next hour");
				continue;
			};

			match prune(&db, leptoskit_db::now(), policy.retention_days).await {
				Ok(removed) if removed > 0 => tail.clear(),
				Ok(_) => {}
				Err(error) => eprintln!("deleting expired analytics failed: {error}"),
			}
		}
	}
}

/// Like [`super::routes_with`], for a dedicated managed database. Runs
/// retention on startup and hourly, including when collection is off.
/// Managed projects keep identity and group data only in expiring events.
pub fn routes<F, Fut>(
	db: Db,
	origin: Option<&str>,
	config: IngestConfig,
	callers: impl rpc::server::Identify,
	policy: F,
) -> (Router, rpc::server::Live)
where
	F: Fn() -> Fut + Send + Sync + 'static,
	Fut: Future<Output = rpc::Result<Policy>> + Send + 'static,
{
	serve::build(
		db,
		origin,
		config,
		callers,
		Some(Source(Arc::new(move || Box::pin(policy())))),
	)
}

/// Remove expired usage data from a managed database. Receipt time is
/// trusted even if the device clock is wrong. Discard visits touching an
/// expired event so an entry page or referrer cannot outlive its source.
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
		"DELETE FROM apm_windows WHERE \"end\" <= ?1",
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
		_ => Err(leptoskit_db::DbError::Query("invalid event counter".into())),
	}
}
