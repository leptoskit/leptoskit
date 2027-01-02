use futures::FutureExt as _;
use tokio::sync::Notify;
use tokio::time::timeout;

use super::*;
use crate::service::Ack;
use crate::service::IngestError;

#[tokio::test]
async fn queue_charge_survives_queued_ack_and_cancel_until_the_writer_finishes() {
	for ack in [Ack::Queued, Ack::Committed] {
		let now = leptoskit_db::now();
		let bytes = page(now, 1).bytes();
		let budgets = Budgets::new(bytes, 1);
		let db = leptoskit_db::testing::sqlite_migrated(MIGRATIONS).await;
		let other_db = leptoskit_db::testing::sqlite_migrated(MIGRATIONS).await;

		let config = IngestConfig {
			batch_rows: 1,
			queue_bytes: bytes,
			..Default::default()
		};
		let writer =
			Ingest::with_budgets(db.clone(), IngestConfig { ack, ..config }, Some(&budgets));
		let other = Ingest::with_budgets(other_db.clone(), config, Some(&budgets));

		let (mut source, _settings) = project().await;
		let (other_source, other_settings) = project().await;
		other_settings.send_modify(|policy| policy.project = Uuid::from_u128(3));
		let other_admission = other_source.admit().await.unwrap();

		// Stop at the first policy lock, after dequeueing and staging the write.
		let entered = Arc::new(Notify::new());
		let (release, gate) = tokio::sync::watch::channel(false);
		let lock = source.lock;
		let signal = Arc::clone(&entered);

		source.lock = Arc::new(move || {
			let mut gate = gate.clone();
			let lock = Arc::clone(&lock);
			signal.notify_one();
			Box::pin(async move {
				gate.wait_for(|open| *open).await.unwrap();
				lock().await
			})
		});

		let admission = source.admit().await.unwrap();
		{
			let response = writer.submit_with(page(now, 1), now, Some(&admission));
			tokio::pin!(response);
			assert!(futures::poll!(&mut response).is_pending());

			if ack == Ack::Queued {
				assert_eq!(
					timeout(Duration::from_secs(5), response)
						.await
						.unwrap()
						.unwrap()
						.stored,
					1
				);
			}

			// Drop a committed-mode caller before the writer finishes.
		}

		assert_eq!(budgets.queue.available_permits(), 0);
		drop(writer);
		timeout(Duration::from_secs(5), entered.notified())
			.await
			.unwrap();
		assert_eq!(budgets.queue.available_permits(), 0);

		let submit = || other.submit_with(page(now, 2), now, Some(&other_admission));
		assert!(matches!(
			submit().now_or_never(),
			Some(Err(IngestError::Full))
		));
		assert_eq!(other.queued_rows(), 0);
		assert_eq!(usage(&other_db).await.unwrap(), 0);

		release.send(true).unwrap();
		drop(
			timeout(
				Duration::from_secs(5),
				budgets.queue.acquire_many(bytes.try_into().unwrap()),
			)
			.await
			.unwrap()
			.unwrap(),
		);
		assert_eq!(usage(&db).await.unwrap(), 1);
		assert_eq!(submit().await.unwrap().stored, 1);
		assert_eq!(usage(&other_db).await.unwrap(), 1);
		// The independent tail budget cannot fit even one entry.
		assert_eq!(other.tail().since(0), (vec![], 1, true));
		assert_eq!(budgets.tail.available_permits(), 1);
	}
}

#[tokio::test]
async fn failed_commit_releases_the_queue_and_does_not_touch_the_tail() {
	let now = leptoskit_db::now();
	let bytes = page(now, 1).bytes();
	let budgets = Budgets::new(bytes, 1024);
	let db = leptoskit_db::testing::sqlite_migrated(MIGRATIONS).await;
	let (source, settings) = project().await;
	let stale = source.admit().await.unwrap();
	settings.send_modify(|policy| policy.revision += 1);
	let writer = Ingest::with_budgets(db.clone(), IngestConfig::default(), Some(&budgets));

	assert!(matches!(
		writer.submit_with(page(now, 1), now, Some(&stale)).await,
		Err(IngestError::Database(_))
	));
	assert_eq!(budgets.queue.available_permits(), bytes);
	assert_eq!(budgets.tail.available_permits(), 1024);
	assert_eq!(writer.tail().since(0), (vec![], 0, false));

	let fresh = source.admit().await.unwrap();
	assert_eq!(
		writer
			.submit_with(page(now, 2), now, Some(&fresh))
			.await
			.unwrap()
			.stored,
		1
	);
	assert_eq!(usage(&db).await.unwrap(), 1);
	assert_eq!(writer.tail().since(0).0.len(), 1);
	assert!(budgets.tail.available_permits() < 1024);
}
