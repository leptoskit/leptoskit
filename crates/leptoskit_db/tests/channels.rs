//! Postgres `LISTEN`/`NOTIFY` channel pub/sub and SQLite no-op behaviour.

#![cfg(all(feature = "postgres", feature = "sqlite"))]

mod support;

use std::time::Duration;
use std::time::Instant;

use leptoskit_db::Db;

#[tokio::test]
async fn sqlite_channel_api_validates_and_noops() {
	let db = Db::connect("sqlite::memory:").await.expect("sqlite");

	db.notify_channel("leptoskit_cloud_jobs", "job")
		.await
		.expect("valid channel is a no-op on SQLite");
	let listener = db
		.listen_channel("leptoskit_cloud_jobs", |_| {})
		.await
		.expect("valid channel returns Ok(None) on SQLite");
	assert!(listener.is_none());

	let max_len = "a".repeat(63);
	db.notify_channel(&max_len, "ok")
		.await
		.expect("63-char channel is valid");

	let too_long = "a".repeat(64);
	for invalid in [
		"",
		too_long.as_str(),
		"bad-channel",
		"bad channel",
		"bad;DROP TABLE x",
		"bad.channel",
	] {
		assert!(
			db.notify_channel(invalid, "x").await.is_err(),
			"notify_channel should reject `{invalid}`"
		);
		assert!(
			db.listen_channel(invalid, |_| {}).await.is_err(),
			"listen_channel should reject `{invalid}`"
		);
	}
}

#[tokio::test]
async fn postgres_listen_channel_receives_notify_quickly_and_stops_on_drop() {
	let Some(cluster) = support::postgres::PostgresCluster::start() else {
		return;
	};
	let url = cluster.database();
	let listener_db = Db::connect(&url).await.expect("listener pool");
	let notifier_db = Db::connect(&url).await.expect("notifier pool");

	let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<String>();
	let listener = listener_db
		.listen_channel("leptoskit_test_jobs", move |payload| {
			let _ = tx.send(payload);
		})
		.await
		.expect("listen_channel")
		.expect("Postgres returns Some(ChannelListener)");

	// `listen_channel` waits until `LISTEN` has taken effect, so an immediate
	// `notify_channel` from another connection must arrive quickly.
	let sent_at = Instant::now();
	notifier_db
		.notify_channel("leptoskit_test_jobs", "job-1")
		.await
		.expect("notify 1");
	let first = tokio::time::timeout(Duration::from_millis(200), rx.recv())
		.await
		.expect("received within 200ms")
		.expect("channel open");
	let elapsed = sent_at.elapsed();
	assert_eq!(first, "job-1");
	assert!(
		elapsed < Duration::from_millis(200),
		"notification took {elapsed:?}"
	);

	// Notifications on another channel are ignored; a second payload on the
	// subscribed channel arrives with its exact payload.
	notifier_db
		.notify_channel("other_channel", "ignored")
		.await
		.expect("notify other");
	notifier_db
		.notify_channel("leptoskit_test_jobs", "job-2")
		.await
		.expect("notify 2");
	let second = tokio::time::timeout(Duration::from_millis(200), rx.recv())
		.await
		.expect("second received within 200ms")
		.expect("channel open");
	assert_eq!(second, "job-2");

	// Dropping `ChannelListener` stops the background listener task cleanly,
	// dropping the closure (closing `tx`) so `rx.recv()` returns `None`.
	drop(listener);
	let closed = tokio::time::timeout(Duration::from_millis(500), rx.recv())
		.await
		.expect("listener stops cleanly after drop");
	assert!(
		closed.is_none(),
		"expected listener task to exit on drop, got {closed:?}"
	);

	// Sending another notification after drop does not panic or error.
	notifier_db
		.notify_channel("leptoskit_test_jobs", "after-drop")
		.await
		.expect("notify after drop");
}
