use super::*;
use crate::service::Ack;
use crate::service::IngestError;

async fn measured(db: &Db) -> i64 {
	let tx = db.begin().await.unwrap();
	let (_, stored) = storage::lock(&tx).await.unwrap();
	let actual = storage::refresh(&tx).await.unwrap();
	assert_eq!(stored, Some(actual));
	tx.rollback().await.unwrap();
	actual
}

async fn seed_existing_rows(db: &Db, now: Timestamp) {
	// A pre-migration project already has a catalogue. A crash warning
	// shares the warning table but must consume none of the allowance.
	let tx = db.begin().await.unwrap();
	run(
		&tx,
		"INSERT INTO event_definitions (name, first_seen, last_seen, volume) VALUES ('é', ?1, ?1, 1)",
		vec![Value::Timestamp(now)],
	)
	.await
	.unwrap();
	run(&tx, "INSERT INTO ingestion_warnings (id, \"at\", reason, count, detail) VALUES (?1, ?2, 'crashes_rate_limited', 1, 'crash')",
		vec![Value::Uuid(Uuid::new_v4()), Value::Timestamp(now)]).await.unwrap();
	tx.commit().await.unwrap();
}

async fn check_storage(db: Db) {
	let (source, _settings) = project().await;
	let admission = source.admit().await.unwrap();
	let now = leptoskit_db::now();
	let writer = |bytes, ack| {
		Ingest::start_writer(
			db.clone(),
			IngestConfig {
				managed_usage_storage_bytes: bytes,
				batch_rows: 1,
				ack,
				..Default::default()
			},
			true,
		)
	};

	seed_existing_rows(&db, now).await;
	let probe = writer(u64::MAX, Ack::Committed);
	let mut event = page(now, 1);
	let uuid = event.rows[0].uuid;
	probe
		.submit_with(event, now, Some(&admission))
		.await
		.unwrap();
	let used = measured(&db).await;
	// A retry changes neither the visit nor the stored byte count.
	event = page(now, 1);
	event.rows[0].uuid = uuid;

	assert_eq!(
		probe
			.submit_with(event, now, Some(&admission))
			.await
			.unwrap()
			.duplicates,
		1
	);
	assert_eq!(measured(&db).await, used);

	// Only a warning would be new. One free byte cannot cover it, even
	// when the caller asks for an acknowledgement before commit.
	for ack in [Ack::Queued, Ack::Committed] {
		let limited = writer(used.cast_unsigned() + 1, ack);
		let mut retry = page(now, 1);
		retry.rows[0].uuid = uuid;
		retry.clamped = 1;
		assert!(matches!(
			limited.submit_with(retry, now, Some(&admission)).await,
			Err(IngestError::StorageFull)
		));
		assert_eq!(limited.tail().since(0).0.len(), 0);
		assert_eq!(measured(&db).await, used);
	}

	compete_for_last_event(&db, &admission, now, used).await;
	assert_eq!(prune_through(&db, now).await.unwrap().0, 2);
	assert_eq!(measured(&db).await, 2 * 128 + 2 + 9); // é and $pageview
	assert_eq!(
		db.fetch(Statement::new(
			"SELECT id FROM ingestion_warnings WHERE reason = 'crashes_rate_limited'",
			vec![]
		))
		.await
		.unwrap()
		.len(),
		1
	);
}

async fn compete_for_last_event(db: &Db, admission: &Admission, now: Timestamp, used: i64) {
	// Both replicas have room for exactly the same one event. The second
	// must see the first commit, even if both start together.
	let another = page(now, 1);
	let row = &another.rows[0];
	let limit = used.cast_unsigned()
		+ 128 + (row.name.len() + row.distinct_id.len() + row.properties.len()) as u64;
	let replica = || {
		Ingest::start_writer(
			db.clone(),
			IngestConfig {
				managed_usage_storage_bytes: limit,
				..Default::default()
			},
			true,
		)
	};
	let a = replica();
	let b = replica();
	let (one, two) = tokio::join!(
		a.submit_with(another, now, Some(admission)),
		b.submit_with(page(now, 1), now, Some(admission))
	);
	assert!(matches!(
		(one, two),
		(Ok(_), Err(IngestError::StorageFull)) | (Err(IngestError::StorageFull), Ok(_))
	));

	assert_eq!(measured(db).await.cast_unsigned(), limit);
}

#[tokio::test]
async fn sqlite_storage_rollback_and_replica_accounting() {
	check_storage(leptoskit_db::testing::sqlite_migrated(MIGRATIONS).await).await;
}

#[cfg(feature = "postgres")]
#[tokio::test]
#[ignore = "requires LEPTOSKIT_ANALYTICS_TEST_POSTGRES pointing to an empty private test database"]
async fn postgres_storage_rollback_and_replica_accounting() {
	let url = std::env::var("LEPTOSKIT_ANALYTICS_TEST_POSTGRES").expect("private Postgres URL");
	let db = Db::connect(&url).await.unwrap();
	db.migrate(crate::service::POSTGRES_MIGRATIONS)
		.await
		.unwrap();
	check_storage(db).await;
}
