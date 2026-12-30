//! Integration tests for singleflight stampede coalescing, live push
//! invalidations, cache-tag purges, and immutable revision rollback.

use std::sync::Arc;
use std::time::Duration;

use leptoskit_cms as cms;
use leptoskit_cms::Actor;
use leptoskit_cms::CmsClient;
use leptoskit_cms::CmsSlotKey as _;
use leptoskit_cms::InstantRead;
use leptoskit_cms::LiveRead;
use leptoskit_cms::MemoryCmsOrigin;
use leptoskit_cms::SimulatedNetworkOrigin;
use leptoskit_cms::SlotValue;
use leptoskit_config::CmsCacheConfig;

#[derive(Clone, Copy, Debug, PartialEq, Eq, cms::Slots)]
enum LiveSlots {
	#[cms(key = "home.announcement")]
	Announcement,
}

#[tokio::test]
async fn sixty_four_concurrent_readers_coalesce_to_a_single_origin_fetch() {
	let memory = MemoryCmsOrigin::new();
	memory
		.publish(
			LiveSlots::Announcement.key(),
			"en",
			SlotValue::Text("Coalesced Content".to_owned()),
			Actor::System,
			None,
		)
		.unwrap();

	let net = Arc::new(SimulatedNetworkOrigin::new(memory, 60));
	let client = CmsClient::new(Arc::clone(&net), CmsCacheConfig::default());

	let mut handles = Vec::with_capacity(64);
	for _ in 0..64 {
		let c = client.clone();
		handles.push(tokio::spawn(async move {
			c.read_slot_live(LiveSlots::Announcement, "en").await
		}));
	}

	for handle in handles {
		match handle.await.unwrap() {
			LiveRead::Fresh(entry) => {
				assert_eq!(
					entry.entry.value,
					SlotValue::Text("Coalesced Content".to_owned())
				);
			}
			other => panic!("expected fresh coalesced result, got {other:?}"),
		}
	}

	assert_eq!(
		net.fetch_count(),
		1,
		"expected singleflight to issue exactly 1 origin call for 64 concurrent readers"
	);
	assert_eq!(client.stats().coalesced_waiters, 63);
}

#[tokio::test]
async fn push_invalidation_and_rollback_update_l0_immediately_without_polling() {
	let origin = Arc::new(MemoryCmsOrigin::new());
	let rev1 = origin
		.publish(
			LiveSlots::Announcement.key(),
			"en",
			SlotValue::Text("Launch Day Announcement v1".to_owned()),
			Actor::Human {
				id: "alice".to_owned(),
			},
			Some("initial".to_owned()),
		)
		.unwrap();
	assert_eq!(rev1.revision, 1);

	let client = CmsClient::new(Arc::clone(&origin), CmsCacheConfig::default());
	let listener = client
		.spawn_invalidation_listener()
		.expect("origin supports push invalidations");

	// Initial read warms L0 with rev 1.
	let _ = client.read_slot_live(LiveSlots::Announcement, "en").await;

	// Editor publishes rev 2 (a typo!). Push invalidation updates L0 automatically.
	let rev2 = origin
		.publish(
			LiveSlots::Announcement.key(),
			"en",
			SlotValue::Text("Accidental Typo v2".to_owned()),
			Actor::Human {
				id: "alice".to_owned(),
			},
			Some("v2".to_owned()),
		)
		.unwrap();
	assert_eq!(rev2.revision, 2);

	tokio::time::sleep(Duration::from_millis(25)).await;
	match client.read_slot_instant(LiveSlots::Announcement, "en") {
		InstantRead::Ready { entry, stale, .. } => {
			assert!(!stale);
			assert_eq!(entry.entry.revision, 2);
			assert_eq!(
				entry.entry.value,
				SlotValue::Text("Accidental Typo v2".to_owned())
			);
		}
		other => panic!("expected pushed rev 2 in L0, got {other:?}"),
	}

	// Instant rollback to revision 1 creates immutable rev 3 with rev 1 content
	// and immediately pushes the fix to connected clients.
	let rev3 = origin
		.rollback(
			LiveSlots::Announcement.key(),
			"en",
			1,
			Actor::Human {
				id: "alice".to_owned(),
			},
		)
		.unwrap();
	assert_eq!(rev3.revision, 3);
	assert_eq!(
		origin.revisions(LiveSlots::Announcement.key(), "en").len(),
		3
	);

	tokio::time::sleep(Duration::from_millis(25)).await;
	match client.read_slot_instant(LiveSlots::Announcement, "en") {
		InstantRead::Ready { entry, .. } => {
			assert_eq!(entry.entry.revision, 3);
			assert_eq!(
				entry.entry.value,
				SlotValue::Text("Launch Day Announcement v1".to_owned())
			);
		}
		other => panic!("expected rolled-back rev 3 in L0, got {other:?}"),
	}

	// Broad tag purge evicts matching L0 entries immediately.
	origin.purge_tag("cms:slot:home.announcement");
	tokio::time::sleep(Duration::from_millis(25)).await;
	assert_eq!(
		client.read_slot_instant(LiveSlots::Announcement, "en"),
		InstantRead::ColdMiss
	);

	listener.abort();
}
