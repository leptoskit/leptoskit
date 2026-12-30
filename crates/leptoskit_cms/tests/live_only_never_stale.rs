//! Adversarial integration tests proving `FreshnessPolicy::LiveOnly`
//! (`no-stale`) slots — such as live prices and inventory — NEVER display stale
//! cached values across L0 memory, L1 disk snapshots, SSR hydration blobs,
//! slow networks, or offline outages.

use std::sync::Arc;

use leptoskit_cms as cms;
use leptoskit_cms::Actor;
use leptoskit_cms::CachedEntry;
use leptoskit_cms::CmsClient;
use leptoskit_cms::CmsSlotKey as _;
use leptoskit_cms::CmsSnapshotEnvelope;
use leptoskit_cms::FreshnessPolicy;
use leptoskit_cms::InstantRead;
use leptoskit_cms::LiveRead;
use leptoskit_cms::MemoryCmsOrigin;
use leptoskit_cms::MemorySnapshotStore;
use leptoskit_cms::SimulatedNetworkOrigin;
use leptoskit_cms::SlotValue;
use leptoskit_cms::encode_snapshot_wire;
use leptoskit_config::CmsCacheConfig;
use serde::Deserialize;
use serde::Serialize;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct LivePrice {
	cents: u64,
	formatted: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, cms::Slots)]
enum StorefrontSlots {
	#[cms(key = "pricing.pro-monthly", freshness = "live-only")]
	ProMonthlyPrice,
	/// Declared with default SWR in Rust, but tightened to `live-only` via
	/// `[cms.cache].live_only_slots = ["inventory.*"]` in `leptoskit.toml`.
	#[cms(key = "inventory.widget-stock")]
	WidgetStock,
	#[cms(key = "marketing.tagline")]
	Tagline,
}

#[tokio::test]
async fn live_price_never_serves_stale_value_when_offline_or_updated() {
	let origin = MemoryCmsOrigin::new();
	origin
		.publish(
			StorefrontSlots::ProMonthlyPrice.key(),
			"en",
			SlotValue::from_json(&LivePrice {
				cents: 2900,
				formatted: "$29/mo".to_owned(),
			})
			.unwrap(),
			Actor::System,
			None,
		)
		.unwrap();
	origin
		.publish(
			StorefrontSlots::Tagline.key(),
			"en",
			SlotValue::Text("Fast CMS Copy".to_owned()),
			Actor::System,
			None,
		)
		.unwrap();

	let net = Arc::new(SimulatedNetworkOrigin::new(origin, 0));
	let l1 = Arc::new(MemorySnapshotStore::new());
	let cfg = CmsCacheConfig {
		live_only_slots: vec!["inventory.*".to_owned()],
		..CmsCacheConfig::default()
	};

	let client = CmsClient::new(Arc::clone(&net), cfg.clone())
		.with_snapshot_store(Arc::clone(&l1) as Arc<dyn cms::SnapshotStore>);

	// 1. Live fetch returns fresh $29/mo price.
	match client
		.read_slot_live(StorefrontSlots::ProMonthlyPrice, "en")
		.await
	{
		LiveRead::Fresh(entry) => {
			let price: LivePrice = entry.entry.value.decode_json().unwrap();
			assert_eq!(price.cents, 2900);
		}
		other => panic!("expected fresh live price, got {other:?}"),
	}

	// 2. Even immediately after a live fetch, L0 MUST NOT cache the live price:
	//    `read_slot_instant` MUST return `PendingLive` (never stale/cached).
	assert_eq!(
		client.read_slot_instant(StorefrontSlots::ProMonthlyPrice, "en"),
		InstantRead::PendingLive
	);
	assert_eq!(client.l0_len(), 0);

	// 3. Prefetching a mixed list caches the marketing tagline, skips LiveOnly price.
	client
		.prefetch_slots(
			&[StorefrontSlots::ProMonthlyPrice, StorefrontSlots::Tagline],
			"en",
		)
		.await;
	assert_eq!(client.l0_len(), 1);
	assert!(matches!(
		client.read_slot_instant(StorefrontSlots::Tagline, "en"),
		InstantRead::Ready { .. }
	));
	assert_eq!(
		client.read_slot_instant(StorefrontSlots::ProMonthlyPrice, "en"),
		InstantRead::PendingLive
	);

	// 4. Price changes on origin ($29 -> $49) — next live read sees $49 immediately.
	net.inner()
		.publish(
			StorefrontSlots::ProMonthlyPrice.key(),
			"en",
			SlotValue::from_json(&LivePrice {
				cents: 4900,
				formatted: "$49/mo".to_owned(),
			})
			.unwrap(),
			Actor::System,
			None,
		)
		.unwrap();
	match client
		.read_slot_live(StorefrontSlots::ProMonthlyPrice, "en")
		.await
	{
		LiveRead::Fresh(entry) => {
			let price: LivePrice = entry.entry.value.decode_json().unwrap();
			assert_eq!(price.cents, 4900);
		}
		other => panic!("expected updated $49 live price, got {other:?}"),
	}

	// 5. Network drops completely offline:
	//    - Tagline STILL paints instantly from cache!
	//    - Live price MUST return `Unavailable` (NEVER stale $29 or $49!).
	net.set_offline(true);
	assert!(matches!(
		client.read_slot_instant(StorefrontSlots::Tagline, "en"),
		InstantRead::Ready { .. }
	));
	let offline_price = client
		.read_slot_live(StorefrontSlots::ProMonthlyPrice, "en")
		.await;
	assert!(
		matches!(offline_price, LiveRead::Unavailable(_)),
		"LiveOnly price leaked stale value while offline: {offline_price:?}"
	);

	// 6. Config-level `live_only_slots = ["inventory.*"]` enforces zero-stale even
	//    when the Rust enum variant did not declare `freshness = "live-only"`.
	assert_eq!(
		client.read_slot_instant(StorefrontSlots::WidgetStock, "en"),
		InstantRead::PendingLive
	);
	assert!(matches!(
		client
			.read_slot_live(StorefrontSlots::WidgetStock, "en")
			.await,
		LiveRead::Unavailable(_)
	));
}

#[test]
fn untrusted_disk_snapshot_and_seed_cannot_inject_live_only_entries() {
	let origin = Arc::new(MemoryCmsOrigin::new());
	let price_entry = origin
		.publish(
			StorefrontSlots::ProMonthlyPrice.key(),
			"en",
			SlotValue::Text("$19/mo STALE".to_owned()),
			Actor::System,
			None,
		)
		.unwrap();
	let stock_entry = origin
		.publish(
			StorefrontSlots::WidgetStock.key(),
			"en",
			SlotValue::Text("999 IN STOCK STALE".to_owned()),
			Actor::System,
			None,
		)
		.unwrap();
	let tagline_entry = origin
		.publish(
			StorefrontSlots::Tagline.key(),
			"en",
			SlotValue::Text("Cached OK".to_owned()),
			Actor::System,
			None,
		)
		.unwrap();

	let cfg = CmsCacheConfig {
		live_only_slots: vec!["inventory.*".to_owned()],
		..CmsCacheConfig::default()
	};
	let client = CmsClient::new(origin, cfg);

	// Direct `seed_entry` refuses both enum-level and config-level LiveOnly entries.
	assert!(!client.seed_entry(
		price_entry.clone(),
		StorefrontSlots::ProMonthlyPrice.freshness()
	));
	assert!(!client.seed_entry(
		stock_entry.clone(),
		StorefrontSlots::WidgetStock.freshness()
	));
	assert!(client.seed_entry(tagline_entry.clone(), StorefrontSlots::Tagline.freshness()));
	assert_eq!(client.l0_len(), 1);

	// Adversarial LKW snapshot blob claiming all 3 entries are cached:
	// hydration MUST strip `pricing.pro-monthly` (LiveOnly policy) AND
	// `inventory.widget-stock` (config wildcard), loading ONLY `marketing.tagline`.
	let poisoned_envelope = CmsSnapshotEnvelope {
		version: 1,
		exported_at_ms: 1_000,
		entries: vec![
			CachedEntry {
				entry: price_entry,
				fetched_at_ms: 1_000,
				policy: FreshnessPolicy::LiveOnly,
			},
			CachedEntry {
				entry: stock_entry,
				fetched_at_ms: 1_000,
				policy: FreshnessPolicy::default(),
			},
			CachedEntry {
				entry: tagline_entry,
				fetched_at_ms: 1_000,
				policy: FreshnessPolicy::default(),
			},
		],
	};
	let poisoned_bytes = encode_snapshot_wire(&poisoned_envelope).unwrap();

	let fresh_client = CmsClient::new(
		Arc::new(MemoryCmsOrigin::new()),
		CmsCacheConfig {
			live_only_slots: vec!["inventory.*".to_owned()],
			..CmsCacheConfig::default()
		},
	);
	let loaded = fresh_client
		.hydrate_from_wire_bytes(&poisoned_bytes)
		.expect("hydrate");
	assert_eq!(loaded, 1);
	assert_eq!(fresh_client.l0_len(), 1);
	assert_eq!(fresh_client.stats().live_only_persistence_skips, 2);
	assert_eq!(
		fresh_client.read_slot_instant(StorefrontSlots::ProMonthlyPrice, "en"),
		InstantRead::PendingLive
	);
	assert_eq!(
		fresh_client.read_slot_instant(StorefrontSlots::WidgetStock, "en"),
		InstantRead::PendingLive
	);
}
