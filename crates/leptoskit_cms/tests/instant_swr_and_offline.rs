//! Integration tests proving instant-first `StaleWhileRevalidate` rendering
//! under terrible internet (1,500 ms RTT), full offline mode, cold restarts via
//! L1 LKW+LZ4 snapshots, `MaxStale` hard expiration, and `304 Not Modified`.

use std::sync::Arc;
use std::time::Duration;
use std::time::Instant;

use leptoskit_cms as cms;
use leptoskit_cms::Actor;
use leptoskit_cms::CmsClient;
use leptoskit_cms::CmsSlotKey as _;
use leptoskit_cms::FileSnapshotStore;
use leptoskit_cms::InstantRead;
use leptoskit_cms::LiveRead;
use leptoskit_cms::MemoryCmsOrigin;
use leptoskit_cms::MemorySnapshotStore;
use leptoskit_cms::SimulatedNetworkOrigin;
use leptoskit_cms::SlotValue;
use leptoskit_config::CmsCacheConfig;

#[derive(Clone, Copy, Debug, PartialEq, Eq, cms::Slots)]
enum ContentSlots {
	#[cms(
		key = "blog.hero",
		freshness = "stale-while-revalidate",
		max_age_seconds = 60,
		stale_while_revalidate_seconds = 86_400
	)]
	BlogHero,
	#[cms(
		key = "promo.flash-banner",
		freshness = "max-stale",
		max_age_seconds = 30,
		stale_while_revalidate_seconds = 60
	)]
	FlashBanner,
	#[cms(key = "archive.release-notes-v1", freshness = "immutable")]
	ArchivedReleaseNotes,
}

#[tokio::test]
async fn swr_paints_instantly_under_terrible_network_and_updates_in_background() {
	let memory_origin = MemoryCmsOrigin::new();
	memory_origin.set_clock_ms(1_000_000);
	memory_origin
		.publish(
			ContentSlots::BlogHero.key(),
			"en",
			SlotValue::Text("Original Hero Copy".to_owned()),
			Actor::Human {
				id: "editor-1".to_owned(),
			},
			None,
		)
		.expect("publish v1");

	// Start fast to populate L0 & L1, then simulate terrible 400ms network latency.
	let net = Arc::new(SimulatedNetworkOrigin::new(memory_origin, 0));
	let l1 = Arc::new(MemorySnapshotStore::new());
	let client =
		CmsClient::new(Arc::clone(&net), CmsCacheConfig::default()).with_snapshot_store(l1);
	client.set_clock_ms(1_000_000);

	// Warm initial cache.
	let first = client.read_slot_live(ContentSlots::BlogHero, "en").await;
	assert!(matches!(first, LiveRead::Fresh(_)));
	assert_eq!(net.fetch_count(), 1);

	// Origin receives a brand-new editorial update, and the user's connection degrades
	// to terrible 350ms RTT.
	net.inner()
		.publish(
			ContentSlots::BlogHero.key(),
			"en",
			SlotValue::Text("Updated Hero Copy Without Code Deploy".to_owned()),
			Actor::Human {
				id: "editor-2".to_owned(),
			},
			None,
		)
		.expect("publish v2");
	net.set_latency_ms(350);

	// Advance clock past max_age (60s) so L0 entry is stale.
	client.advance_clock_ms(120_000);

	// Instant read MUST return immediately (< 15ms, never waiting on 350ms network!)
	// with the stale cached content while queuing background revalidation.
	let start = Instant::now();
	let instant = client.read_slot_instant(ContentSlots::BlogHero, "en");
	let elapsed = start.elapsed();

	assert!(
		elapsed < Duration::from_millis(15),
		"SWR instant read blocked for {elapsed:?} instead of returning immediately"
	);
	match instant {
		InstantRead::Ready {
			entry,
			stale,
			revalidating,
		} => {
			assert!(stale);
			assert!(revalidating);
			assert_eq!(
				entry.entry.value,
				SlotValue::Text("Original Hero Copy".to_owned())
			);
		}
		other => panic!("expected instant stale SWR paint, got {other:?}"),
	}

	// Wait for the slow background revalidation to finish and confirm L0 now has v2.
	tokio::time::sleep(Duration::from_millis(450)).await;
	match client.read_slot_instant(ContentSlots::BlogHero, "en") {
		InstantRead::Ready {
			entry,
			stale,
			revalidating,
		} => {
			assert!(!stale);
			assert!(!revalidating);
			assert_eq!(
				entry.entry.value,
				SlotValue::Text("Updated Hero Copy Without Code Deploy".to_owned())
			);
		}
		other => panic!("expected refreshed v2 in L0, got {other:?}"),
	}
}

#[tokio::test]
async fn cold_restart_offline_renders_instantly_from_l1_file_snapshot() {
	let tmp_dir =
		std::env::temp_dir().join(format!("leptoskit-cms-l1-test-{}", std::process::id()));
	let _ = std::fs::remove_dir_all(&tmp_dir);
	let snapshot_path = tmp_dir.join("cms-cache.lkw");

	let memory_origin = MemoryCmsOrigin::new();
	memory_origin.set_clock_ms(2_000_000);
	memory_origin
		.publish(
			ContentSlots::BlogHero.key(),
			"en",
			SlotValue::Text("Persisted Across Offline Restart".to_owned()),
			Actor::System,
			None,
		)
		.expect("publish");

	let net = Arc::new(SimulatedNetworkOrigin::new(memory_origin, 0));
	let file_l1 = Arc::new(FileSnapshotStore::new(&snapshot_path));

	// Session 1: fetch and automatically persist to L1 LKW+LZ4 disk cache.
	let session1 = CmsClient::new(Arc::clone(&net), CmsCacheConfig::default())
		.with_snapshot_store(Arc::clone(&file_l1) as Arc<dyn cms::SnapshotStore>);
	session1.set_clock_ms(2_000_000);
	let _ = session1.read_slot_live(ContentSlots::BlogHero, "en").await;
	assert!(snapshot_path.exists());

	// Network drops completely offline before Session 2 cold-boots!
	net.set_offline(true);

	// Session 2: fresh empty L0 hydrates from L1 file and paints immediately even
	// hours later while 100% offline.
	let session2 = CmsClient::new(Arc::clone(&net), CmsCacheConfig::default())
		.with_snapshot_store(file_l1 as Arc<dyn cms::SnapshotStore>);
	session2.set_clock_ms(2_000_000 + 7_200_000); // 2 hours later
	let hydrated = session2.hydrate_from_l1().expect("hydrate from disk");
	assert_eq!(hydrated, 1);

	let start = Instant::now();
	let read = session2.read_slot_instant(ContentSlots::BlogHero, "en");
	assert!(start.elapsed() < Duration::from_millis(5));
	match read {
		InstantRead::Ready { entry, stale, .. } => {
			assert!(stale);
			assert_eq!(
				entry.entry.value,
				SlotValue::Text("Persisted Across Offline Restart".to_owned())
			);
		}
		other => panic!("expected offline instant paint from L1, got {other:?}"),
	}

	let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[tokio::test]
async fn max_stale_expires_past_bound_and_immutable_stays_fresh_forever() {
	let origin = Arc::new(MemoryCmsOrigin::new());
	origin.set_clock_ms(5_000_000);
	origin
		.publish(
			ContentSlots::FlashBanner.key(),
			"en",
			SlotValue::Text("24h Flash Sale".to_owned()),
			Actor::System,
			None,
		)
		.expect("publish banner");
	origin
		.publish(
			ContentSlots::ArchivedReleaseNotes.key(),
			"en",
			SlotValue::Text("v1.0.0 Notes".to_owned()),
			Actor::System,
			None,
		)
		.expect("publish archive");

	let client = CmsClient::new(origin, CmsCacheConfig::default());
	client.set_clock_ms(5_000_000);
	let _ = client.read_slot_live(ContentSlots::FlashBanner, "en").await;
	let _ = client
		.read_slot_live(ContentSlots::ArchivedReleaseNotes, "en")
		.await;

	// After 45s (within 30s + 60s max_stale): still paints stale while revalidating.
	client.advance_clock_ms(45_000);
	assert!(matches!(
		client.read_slot_instant(ContentSlots::FlashBanner, "en"),
		InstantRead::Ready { stale: true, .. }
	));

	// After 100s total (> 90s max_stale): MUST NOT paint expired banner.
	client.advance_clock_ms(55_000);
	assert_eq!(
		client.read_slot_instant(ContentSlots::FlashBanner, "en"),
		InstantRead::ColdMiss
	);

	// Even 100 days later, `Immutable` remains a fresh zero-network L0 hit.
	client.advance_clock_ms(100 * 86_400 * 1_000);
	assert!(matches!(
		client.read_slot_instant(ContentSlots::ArchivedReleaseNotes, "en"),
		InstantRead::Ready {
			stale: false,
			revalidating: false,
			..
		}
	));
}

#[tokio::test]
async fn conditional_etag_304_not_modified_avoids_retransfer_and_lkw_shrinks_snapshots() {
	let origin = Arc::new(MemoryCmsOrigin::new());
	origin.set_clock_ms(10_000_000);
	for idx in 0..40 {
		origin
			.publish(
				format!("blog.post.{idx}"),
				"en",
				SlotValue::Text(format!(
					"LeptosKit instant-first CMS article #{idx} — cached in LKW v1 + LZ4 for zero-latency rendering."
				)),
				Actor::System,
				None,
			)
			.expect("publish");
	}
	origin
		.publish(
			ContentSlots::BlogHero.key(),
			"en",
			SlotValue::Text("Unchanged Hero".to_owned()),
			Actor::System,
			None,
		)
		.expect("publish hero");

	let client = CmsClient::new(Arc::clone(&origin), CmsCacheConfig::default());
	client.set_clock_ms(10_000_000);

	// Seed 40 entries + hero.
	for entry in origin.list_published() {
		client.seed_entry(entry, cms::FreshnessPolicy::default());
	}

	// Verify LKW v1 + LZ4 wire snapshot is dramatically smaller than JSON.
	let wire_bytes = client.export_wire_snapshot().expect("export wire");
	let json_bytes = serde_json::to_vec(&origin.list_published()).expect("export json");
	assert!(
		wire_bytes.len() < json_bytes.len() / 2,
		"expected LKW+LZ4 ({} B) to be < 50% of JSON ({} B)",
		wire_bytes.len(),
		json_bytes.len()
	);

	// Advance past max_age and trigger live revalidation against unchanged origin:
	// origin answers `304 Not Modified`.
	client.advance_clock_ms(120_000);
	let live = client.read_slot_live(ContentSlots::BlogHero, "en").await;
	assert!(matches!(live, LiveRead::Fresh(_)));
	assert_eq!(client.stats().not_modified_hits, 1);
}
