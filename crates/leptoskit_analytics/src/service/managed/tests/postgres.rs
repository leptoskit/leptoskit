//! Two production transactions race on separate connections. A third
//! connection pauses the first at a table lock, then observes the wait
//! chain in PostgreSQL itself before letting either transaction finish.

use super::*;
use crate::service::POSTGRES_MIGRATIONS;

async fn wait_for_block(gate: &Tx, chained: bool) {
	let sql = if chained {
		"SELECT 1 FROM pg_locks first_wait, pg_locks second_wait
		 WHERE NOT first_wait.granted AND NOT second_wait.granted
		 AND pg_backend_pid() = ANY(pg_blocking_pids(first_wait.pid))
		 AND first_wait.pid = ANY(pg_blocking_pids(second_wait.pid))
		 AND second_wait.locktype = 'transactionid'"
	} else {
		"SELECT 1 FROM pg_locks WHERE NOT granted AND pg_backend_pid() = ANY(pg_blocking_pids(pid))"
	};
	tokio::time::timeout(Duration::from_secs(10), async {
		while gate
			.fetch(Statement::new(sql, vec![]))
			.await
			.unwrap()
			.is_empty()
		{
			tokio::task::yield_now().await;
		}
	})
	.await
	.expect("expected PostgreSQL lock wait did not occur");
}

async fn counts(db: &Db) -> Vec<Value> {
	db.fetch(Statement::new(
		"SELECT (SELECT count(*) FROM events), (SELECT count(*) FROM sessions),
		 (SELECT count(*) FROM contexts), (SELECT count(*) FROM events e
		 JOIN contexts c ON c.id = e.context_id JOIN sessions s ON s.id = e.session_id
		 WHERE s.entry_pathname = '/first' AND c.properties LIKE '%Test%')",
		vec![],
	))
	.await
	.unwrap()
	.remove(0)
}

#[tokio::test]
#[ignore = "requires LEPTOSKIT_ANALYTICS_TEST_POSTGRES pointing to an empty private test database"]
async fn postgres_retention_serializes_sweeps_with_managed_writes() {
	let url = std::env::var("LEPTOSKIT_ANALYTICS_TEST_POSTGRES").expect("private Postgres URL");
	let db = Db::connect(&url).await.unwrap();
	db.migrate(POSTGRES_MIGRATIONS).await.unwrap();
	db.rollback(POSTGRES_MIGRATIONS, 1).await.unwrap();
	db.migrate(POSTGRES_MIGRATIONS).await.unwrap();
	let (source, _settings) = project().await;
	let admission = source.admit().await.unwrap();
	let writer = Ingest::start_writer(db.clone(), IngestConfig::default(), true);
	let now = leptoskit_db::now();
	let cutoff = now - TimeDelta::days(7);

	// SELECT in the session delete is allowed. Pause the subsequent
	// event delete, then try to stage an expired pageview and its visit.
	let gate = db.begin().await.unwrap();
	run(&gate, "LOCK TABLE events IN SHARE MODE", vec![])
		.await
		.unwrap();
	let sweep = tokio::spawn({
		let db = db.clone();
		async move { prune_through(&db, cutoff).await.unwrap() }
	});
	wait_for_block(&gate, false).await;
	let (expired, ()) = tokio::join!(
		writer.submit_with(page(cutoff, 1), cutoff, Some(&admission)),
		async {
			wait_for_block(&gate, true).await;
			gate.rollback().await.unwrap();
		}
	);
	assert_eq!(sweep.await.unwrap(), (0, cutoff));
	assert_eq!(expired.unwrap().stored, 0);
	assert_eq!(counts(&db).await, vec![Value::Int(0); 4]);
	assert_eq!(prune_through(&db, cutoff).await.unwrap(), (0, cutoff));
	assert_eq!(counts(&db).await, vec![Value::Int(0); 4]);

	// Seed a context that would be unused after the next sweep. Pause
	// a fresh writer after it reuses that context but before commit.
	let next = cutoff + TimeDelta::days(1);
	assert_eq!(
		writer
			.submit_with(page(next, 2), next, Some(&admission))
			.await
			.unwrap()
			.stored,
		1
	);
	assert_eq!(counts(&db).await, vec![Value::Int(1); 4]);
	let gate = db.begin().await.unwrap();
	run(&gate, "LOCK TABLE event_definitions IN SHARE MODE", vec![])
		.await
		.unwrap();
	let fresh = tokio::spawn(async move {
		writer
			.submit_with(page(now, 3), now, Some(&admission))
			.await
			.unwrap()
	});
	wait_for_block(&gate, false).await;
	let (swept, ()) = tokio::join!(prune_through(&db, next), async {
		wait_for_block(&gate, true).await;
		gate.rollback().await.unwrap();
	});
	assert_eq!(fresh.await.unwrap().stored, 1);
	assert_eq!(swept.unwrap(), (1, next));
	assert_eq!(counts(&db).await, vec![Value::Int(1); 4]);
	assert_eq!(prune_through(&db, cutoff).await.unwrap(), (0, next));
	assert_eq!(counts(&db).await, vec![Value::Int(1); 4]);
}
