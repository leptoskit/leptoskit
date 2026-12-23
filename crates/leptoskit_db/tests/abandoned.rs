//! A transaction given up while it is still starting, as when a client hangs
//! up on a request: the connection it was starting on carries nothing over to
//! whoever uses it next.

#![cfg(feature = "sqlite")]

#[cfg(feature = "postgres")]
#[path = "support/postgres.rs"]
#[allow(dead_code, reason = "each test binary uses the helpers it needs")]
mod postgres;

use std::time::Duration;

use leptoskit_db::Connection;
use leptoskit_db::Db;
use leptoskit_db::PoolOptions;
use leptoskit_db::Read;
use leptoskit_db::Statement;
use leptoskit_db::Value;

fn statement(sql: &str) -> Statement {
	Statement {
		sql: sql.into(),
		args: Vec::new(),
	}
}

/// Polls `starting` once, so that it has sent its `BEGIN`, and drops it. Now
/// and then SQLite is quick enough to have started, which is given up too.
async fn give_up<T>(starting: impl Future<Output = T>) {
	drop(tokio::time::timeout(Duration::ZERO, starting).await);
}

/// An in-memory database is its connection: losing one loses every table.
#[tokio::test]
async fn an_in_memory_database_outlives_a_transaction_given_up_as_it_starts() {
	let db = Db::connect("sqlite::memory:").await.unwrap();
	db.run_script("CREATE TABLE notes (id INTEGER)")
		.await
		.unwrap();

	for _ in 0..2_000 {
		give_up(db.begin_serializable()).await;
		db.execute(statement("INSERT INTO notes VALUES (1)"))
			.await
			.unwrap();
	}

	assert_eq!(
		db.fetch(statement("SELECT count(*) FROM notes"))
			.await
			.unwrap(),
		[[Value::Int(2_000)]]
	);
}

/// A write on a connection that is still in someone else's transaction
/// reports success, and is gone when the connection is.
#[cfg(feature = "postgres")]
#[tokio::test]
async fn a_write_after_a_transaction_given_up_as_it_starts_is_kept() {
	let Some(cluster) = postgres::PostgresCluster::start() else {
		return;
	};
	let url = cluster.database();
	let db = Db::connect_with(&url, PoolOptions { max_connections: 1 })
		.await
		.unwrap();
	let other = Db::connect(&url).await.unwrap();
	db.run_script("CREATE TABLE notes (id BIGINT)")
		.await
		.unwrap();

	for round in 1..=20 {
		give_up(db.begin_serializable()).await;
		db.execute(statement("INSERT INTO notes VALUES (1)"))
			.await
			.unwrap();
		assert_eq!(
			other
				.fetch(statement("SELECT count(*) FROM notes"))
				.await
				.unwrap(),
			[[Value::Int(round)]]
		);
	}
}
