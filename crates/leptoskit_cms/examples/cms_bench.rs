//! Deterministic CMS instant-first cache, freshness, and rendering benchmark
//! runner consumed by `benchmarks/scripts/cms_bench.ts` in CI.
//!
//! Locks in:
//! - Sub-microsecond L0 zero-copy `Arc` slot lookups & throughput;
//! - Instant (< 5 ms) Time-To-First-Visible for cached SWR slots under a
//!   simulated 2,000 ms terrible network;
//! - L1 `leptoskit_wire` (LKW v1 + LZ4) cold-start snapshot encode/hydrate
//!   latency and compressed byte budget;
//! - 50-slot + Canvist `RichTextView` + `DelayedLoading` page assembly & style
//!   resolution latency;
//! - 64-way singleflight stampede coalescing;
//! - Canvist CRDT `CollabRoom` concurrent 2-editor + AI-agent merge convergence;
//! - `CmsSearchIndex` TF-IDF search over 200 published entries;
//! - `ReleaseManager` atomic 20-entry Content Release publish + rollback;
//! - Canvist `CanvasArtboard` `1200×630` `OpenGraph` PNG + XML-safe SVG rendering;
//! - Hard correctness gate (`0` failures required): zero SWR terrible-network
//!   blocking, zero `LiveOnly` stale leaks (L0, L1, offline, poisoned wire),
//!   singleflight `fetch_count == 1`, zero XSS URLs surviving `RichTextView`,
//!   CRDT convergence + `DecodeLimits` rejection, atomic release rollback
//!   fidelity, search hit accuracy, and valid PNG magic / escaped SVG.
//!
//! Run with:
//! `cargo run --quiet --release -p leptoskit_cms --example cms_bench`

use std::collections::BTreeMap;
use std::hint::black_box;
use std::sync::Arc;
use std::time::Instant;

use leptoskit_canvist::CanvasArtboard;
use leptoskit_canvist::CollabDelta;
use leptoskit_canvist::CollabRoom;
use leptoskit_canvist::DecodeLimits;
use leptoskit_cms as cms;
use leptoskit_cms::Actor;
use leptoskit_cms::CachedEntry;
use leptoskit_cms::CmsClient;
use leptoskit_cms::CmsSearchIndex;
use leptoskit_cms::CmsSlotKey as _;
use leptoskit_cms::CmsSnapshotEnvelope;
use leptoskit_cms::FreshnessPolicy;
use leptoskit_cms::InstantRead;
use leptoskit_cms::LiveRead;
use leptoskit_cms::MediaRef;
use leptoskit_cms::MemoryCmsOrigin;
use leptoskit_cms::ReleaseChange;
use leptoskit_cms::ReleaseManager;
use leptoskit_cms::RichBlock;
use leptoskit_cms::RichText;
use leptoskit_cms::SimulatedNetworkOrigin;
use leptoskit_cms::SlotValue;
use leptoskit_cms::TextRun;
use leptoskit_cms::encode_snapshot_wire;
use leptoskit_config::CmsCacheConfig;
use leptoskit_native::StyleContext;
use leptoskit_native::components::DelayedLoading;
use leptoskit_native::components::LoadingState;
use leptoskit_native::components::SkeletonText;
use leptoskit_native::components::Text;
use leptoskit_native::components::View;
use serde::Serialize;

const L0_LOOKUP_ITERS: usize = 100_000;
const SNAPSHOT_SLOTS: usize = 200;
const SNAPSHOT_ITERS: usize = 20;
const PAGE_SLOTS: usize = 50;
const PAGE_RENDER_ITERS: usize = 100;
const SINGLEFLIGHT_READERS: usize = 64;
const SINGLEFLIGHT_ORIGIN_DELAY_MS: u64 = 25;
const TERRIBLE_NETWORK_RTT_MS: u64 = 2_000;
const SWR_INSTANT_BUDGET_MS: f64 = 5.0;
const CRDT_DELTA_COUNT: usize = 100;
const SEARCH_QUERIES: usize = 100;
const RELEASE_SLOTS: usize = 20;
const OG_RENDER_ITERS: usize = 5;
const MS_PER_SEC: f64 = 1_000.0;
const BASE_UNIX_MS: u64 = 1_750_000_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, cms::Slots)]
enum BenchSlots {
	#[cms(
		key = "blog.hero",
		freshness = "stale-while-revalidate",
		max_age_seconds = 60,
		stale_while_revalidate_seconds = 86_400
	)]
	BlogHero,
	#[cms(key = "about.office-photo", fallback = "/assets/office.webp")]
	AboutOfficePhoto,
	#[cms(key = "pricing.pro-monthly", freshness = "live-only")]
	LivePrice,
	#[cms(key = "home.stampede-banner")]
	StampedeBanner,
}

#[derive(Serialize)]
struct MetricEntry {
	unit: &'static str,
	class: &'static str,
	label: &'static str,
	value: f64,
}

#[derive(Serialize)]
struct BenchOutput {
	metrics: BTreeMap<&'static str, MetricEntry>,
}

type MetricsMap = BTreeMap<&'static str, MetricEntry>;

fn push_metric(
	metrics: &mut MetricsMap,
	id: &'static str,
	unit: &'static str,
	class: &'static str,
	label: &'static str,
	value: f64,
) {
	metrics.insert(
		id,
		MetricEntry {
			unit,
			class,
			label,
			value,
		},
	);
}

fn elapsed_ms(start: Instant) -> f64 {
	start.elapsed().as_secs_f64() * MS_PER_SEC
}

fn bench_l0_lookup_and_snapshot(metrics: &mut MetricsMap) -> u64 {
	let origin = Arc::new(MemoryCmsOrigin::new());
	origin.set_clock_ms(BASE_UNIX_MS);

	let hero = origin
		.publish(
			BenchSlots::BlogHero.key(),
			"en",
			SlotValue::Text("Instant-First LeptosKit CMS Hero".to_owned()),
			Actor::System,
			None,
		)
		.expect("publish hero");
	let photo = origin
		.publish(
			BenchSlots::AboutOfficePhoto.key(),
			"en",
			SlotValue::Image(MediaRef::new(
				"https://cdn.leptoskit.dev/office.webp",
				"Workspace",
			)),
			Actor::System,
			None,
		)
		.expect("publish photo");

	for idx in 0..SNAPSHOT_SLOTS {
		origin
			.publish(
				format!("content.slot.{idx:03}"),
				"en",
				SlotValue::RichText(RichText::from_markdown(&format!(
					"# Section {idx}\nInstant cached content rendered with zero loading flash.\n- Cached in LKW v1 + LZ4\n- Revalidated silently in background"
				))),
				Actor::System,
				None,
			)
			.expect("publish snapshot slot");
	}

	let client = CmsClient::new(Arc::clone(&origin), CmsCacheConfig::default());
	client.set_clock_ms(BASE_UNIX_MS);
	client.seed_entry(hero, BenchSlots::BlogHero.freshness());
	client.seed_entry(photo, BenchSlots::AboutOfficePhoto.freshness());
	for entry in origin.list_published() {
		client.seed_entry(entry, FreshnessPolicy::default());
	}

	// 1. L0 zero-copy Arc lookup latency & throughput (100,000 reads).
	let start = Instant::now();
	let mut hits = 0u64;
	for _ in 0..L0_LOOKUP_ITERS {
		if let InstantRead::Ready { entry, .. } =
			black_box(client.read_slot_instant(BenchSlots::BlogHero, "en"))
		{
			hits += entry.entry.revision;
		}
	}
	let l0_ms = elapsed_ms(start);
	black_box(hits);
	let l0_per_sec = (L0_LOOKUP_ITERS as f64) / (l0_ms / MS_PER_SEC).max(1e-9);

	push_metric(
		metrics,
		"cms.l0_instant_lookup_100k.ms",
		"ms",
		"latency",
		"L0 zero-copy slot lookup (100,000 reads)",
		l0_ms,
	);
	push_metric(
		metrics,
		"cms.l0_instant_lookup.per_sec",
		"per-sec",
		"throughput",
		"L0 instant slot reads/sec",
		l0_per_sec,
	);

	// 2. L1 LKW v1 + LZ4 snapshot encode & cold-start hydrate (200 slots x 20 iters).
	let start = Instant::now();
	let mut last_wire = Vec::new();
	for _ in 0..SNAPSHOT_ITERS {
		last_wire = black_box(client.export_wire_snapshot().expect("export wire"));
	}
	let encode_ms = elapsed_ms(start);

	let start = Instant::now();
	let mut hydrated_total = 0usize;
	for _ in 0..SNAPSHOT_ITERS {
		let cold = CmsClient::new(Arc::clone(&origin), CmsCacheConfig::default());
		cold.set_clock_ms(BASE_UNIX_MS);
		hydrated_total += cold
			.hydrate_from_wire_bytes(black_box(&last_wire))
			.expect("hydrate wire");
	}
	let hydrate_ms = elapsed_ms(start);
	let raw_json_bytes = serde_json::to_vec(&origin.list_published())
		.expect("json")
		.len();

	push_metric(
		metrics,
		"cms.l1_persist_lkw_lz4_encode_200.ms",
		"ms",
		"duration",
		"L1 LKW+LZ4 snapshot encode (200 slots x 20)",
		encode_ms,
	);
	push_metric(
		metrics,
		"cms.l1_cold_hydrate_200.ms",
		"ms",
		"startup",
		"L1 cold-start snapshot hydrate (200 slots x 20)",
		hydrate_ms,
	);
	push_metric(
		metrics,
		"cms.l1_snapshot_200_lkw_lz4.bytes",
		"bytes",
		"bytes",
		"L1 compressed snapshot size (200 slots, LKW v1 + LZ4)",
		last_wire.len() as f64,
	);
	push_metric(
		metrics,
		"cms.l1_snapshot_200_json_ref.bytes",
		"bytes",
		"bytes",
		"reference uncompressed JSON snapshot (200 slots)",
		raw_json_bytes as f64,
	);

	let mut gate_failures = 0u64;
	if hydrated_total != SNAPSHOT_ITERS * (SNAPSHOT_SLOTS + 2) {
		gate_failures += 1;
	}
	if last_wire.len() >= raw_json_bytes / 2 {
		gate_failures += 1;
	}
	gate_failures
}

fn bench_page_assembly_and_xss_gate(metrics: &mut MetricsMap) -> u64 {
	let origin = Arc::new(MemoryCmsOrigin::new());
	origin.set_clock_ms(BASE_UNIX_MS);
	let rich = RichText {
		schema_version: 1,
		blocks: vec![
			RichBlock::Heading {
				level: 1,
				text: "Instant Editorial Page".to_owned(),
			},
			RichBlock::Paragraph {
				runs: vec![
					TextRun::plain("Zero editor Wasm on public pages. "),
					TextRun::link("LeptosKit Docs", "https://leptoskit.dev"),
					TextRun::link("Blocked Script", "javascript:alert(1)"),
				],
			},
			RichBlock::List {
				ordered: false,
				items: vec![
					"Stale-while-revalidate instant paint".to_owned(),
					"Strict live-only pricing slots".to_owned(),
				],
			},
		],
	};

	let client = CmsClient::new(Arc::clone(&origin), CmsCacheConfig::default());
	client.set_clock_ms(BASE_UNIX_MS);
	for idx in 0..PAGE_SLOTS {
		let entry = origin
			.publish(
				format!("page.slot.{idx:02}"),
				"en",
				SlotValue::Text(format!("Slot content #{idx}")),
				Actor::System,
				None,
			)
			.expect("publish page slot");
		client.seed_entry(entry, FreshnessPolicy::default());
	}

	let style_ctx = StyleContext::default();
	let start = Instant::now();
	let mut total_children = 0usize;
	for _ in 0..PAGE_RENDER_ITERS {
		let mut root = View()
			.class("mx-auto max-w-4xl gap-4 px-6 py-8")
			.child(cms::RichTextView(&rich))
			.child(
				cms::ImageSlot(BenchSlots::AboutOfficePhoto)
					.accessibility_label("Workspace")
					.class("w-full rounded-xl")
					.render_instant(&client, "en"),
			)
			.child(DelayedLoading(200, LoadingState("Live price")))
			.child(
				cms::Slot::<String>(BenchSlots::LivePrice)
					.pending_after_ms(200, || SkeletonText(1))
					.unavailable(|| Text("Live price unavailable"))
					.render_instant(&client, "en", Text),
			);

		for idx in 0..PAGE_SLOTS {
			let key = format!("page.slot.{idx:02}");
			let text = match client.read_key_instant(&key, "en", FreshnessPolicy::default()) {
				InstantRead::Ready { entry, .. } => match &entry.entry.value {
					SlotValue::Text(s) => s.clone(),
					_ => String::new(),
				},
				_ => String::new(),
			};
			root = root.child(Text(text).class("text-base text-slate-700"));
		}

		let resolved = black_box(root.resolved(&style_ctx));
		total_children += resolved.children.len();
	}
	let assemble_ms = elapsed_ms(start);
	black_box(total_children);

	push_metric(
		metrics,
		"cms.page_assemble_50_slots_x100.ms",
		"ms",
		"latency",
		"50-slot + Canvist RichText page assemble & style (100 renders)",
		assemble_ms,
	);

	// XSS gate: verify zero `javascript:` hrefs exist in rendered RichTextView.
	let rendered = cms::RichTextView(&rich);
	fn has_unsafe_href(el: &leptoskit_native::Element) -> bool {
		if el
			.props
			.href()
			.is_some_and(|h| h.to_ascii_lowercase().starts_with("javascript:"))
		{
			return true;
		}
		el.children.iter().any(has_unsafe_href)
	}
	u64::from(has_unsafe_href(&rendered))
}

async fn bench_terrible_net_swr_live_only_and_singleflight(metrics: &mut MetricsMap) -> u64 {
	let mut gate_failures = 0u64;

	let memory = MemoryCmsOrigin::new();
	memory.set_clock_ms(BASE_UNIX_MS);
	let hero_v1 = memory
		.publish(
			BenchSlots::BlogHero.key(),
			"en",
			SlotValue::Text("Cached Hero v1".to_owned()),
			Actor::System,
			None,
		)
		.expect("publish hero");
	let price_v1 = memory
		.publish(
			BenchSlots::LivePrice.key(),
			"en",
			SlotValue::Text("$29/mo".to_owned()),
			Actor::System,
			None,
		)
		.expect("publish price");
	memory
		.publish(
			BenchSlots::StampedeBanner.key(),
			"en",
			SlotValue::Text("Stampede Banner".to_owned()),
			Actor::System,
			None,
		)
		.expect("publish banner");

	// Simulate terrible 2,000 ms network latency for SWR TTFV check.
	let net = Arc::new(SimulatedNetworkOrigin::new(memory, TERRIBLE_NETWORK_RTT_MS));
	let client = CmsClient::new(Arc::clone(&net), CmsCacheConfig::default());
	client.set_clock_ms(BASE_UNIX_MS);
	client.seed_entry(hero_v1, BenchSlots::BlogHero.freshness());

	// Advance clock so cached hero is stale, then measure Time-To-First-Visible
	// under a terrible 2,000 ms network!
	client.advance_clock_ms(120_000);
	let ttfv_start = Instant::now();
	let instant = client.read_slot_instant(BenchSlots::BlogHero, "en");
	let ttfv_ms = elapsed_ms(ttfv_start);

	push_metric(
		metrics,
		"cms.swr_terrible_net_ttfv.ms",
		"ms",
		"latency",
		"SWR Time-To-First-Visible under 2,000 ms terrible network",
		ttfv_ms,
	);

	if !matches!(instant, InstantRead::Ready { stale: true, .. })
		|| ttfv_ms >= SWR_INSTANT_BUDGET_MS
	{
		gate_failures += 1;
	}

	// Adversarial LiveOnly zero-stale gate:
	// 1. Direct seed rejected; 2. Poisoned LKW snapshot rejected; 3. Offline read returns Unavailable.
	if client.seed_entry(price_v1.clone(), BenchSlots::LivePrice.freshness()) {
		gate_failures += 1;
	}
	let poisoned = encode_snapshot_wire(&CmsSnapshotEnvelope {
		version: 1,
		exported_at_ms: BASE_UNIX_MS,
		entries: vec![CachedEntry {
			entry: price_v1,
			fetched_at_ms: BASE_UNIX_MS,
			policy: FreshnessPolicy::LiveOnly,
		}],
	})
	.expect("encode poisoned");
	let loaded_poisoned = client
		.hydrate_from_wire_bytes(&poisoned)
		.expect("hydrate poisoned");
	if loaded_poisoned != 0 {
		gate_failures += 1;
	}
	if client.read_slot_instant(BenchSlots::LivePrice, "en") != InstantRead::PendingLive {
		gate_failures += 1;
	}
	net.set_latency_ms(0);
	net.set_offline(true);
	if !matches!(
		client.read_slot_live(BenchSlots::LivePrice, "en").await,
		LiveRead::Unavailable(_)
	) {
		gate_failures += 1;
	}

	// 64-way singleflight stampede coalescing check over a 25 ms origin.
	// Uses a fresh origin/client so the background BlogHero SWR revalidation
	// spawned earlier under 2,000 ms latency cannot race with fetch_count == 1.
	let sf_memory = MemoryCmsOrigin::new();
	sf_memory.set_clock_ms(BASE_UNIX_MS);
	sf_memory
		.publish(
			BenchSlots::StampedeBanner.key(),
			"en",
			SlotValue::Text("Stampede Banner".to_owned()),
			Actor::System,
			None,
		)
		.expect("publish stampede banner");
	let sf_net = Arc::new(SimulatedNetworkOrigin::new(
		sf_memory,
		SINGLEFLIGHT_ORIGIN_DELAY_MS,
	));
	let sf_client = CmsClient::new(Arc::clone(&sf_net), CmsCacheConfig::default());
	sf_client.set_clock_ms(BASE_UNIX_MS);

	let sf_start = Instant::now();
	let mut handles = Vec::with_capacity(SINGLEFLIGHT_READERS);
	for _ in 0..SINGLEFLIGHT_READERS {
		let c = sf_client.clone();
		handles.push(tokio::spawn(async move {
			c.read_slot_live(BenchSlots::StampedeBanner, "en").await
		}));
	}
	for handle in handles {
		if !matches!(handle.await, Ok(LiveRead::Fresh(_))) {
			gate_failures += 1;
		}
	}
	let sf_ms = elapsed_ms(sf_start);
	if sf_net.fetch_count() != 1 {
		gate_failures += 1;
	}

	push_metric(
		metrics,
		"cms.singleflight_64_readers.ms",
		"ms",
		"duration",
		"64-way singleflight stampede coalescing (25 ms origin)",
		sf_ms,
	);

	gate_failures
}

fn bench_crdt_collab_merge(metrics: &mut MetricsMap) -> u64 {
	let mut gate_failures = 0u64;
	let limits = DecodeLimits::relay_default();

	let mut alice = CollabRoom::new("entry:privacy-policy:en");
	let mut bob = CollabRoom::new("entry:privacy-policy:en");
	let mut agent = CollabRoom::new("entry:privacy-policy:en");

	let start = Instant::now();
	let mut wire_deltas = Vec::with_capacity(CRDT_DELTA_COUNT);
	for idx in 0..CRDT_DELTA_COUNT {
		let delta = match idx % 3 {
			0 => alice
				.upsert_block(
					"person:alice",
					format!("blk-a-{idx}"),
					"paragraph",
					format!("Alice section {idx}: transparent data handling."),
					(idx as u64) * 10,
				)
				.expect("alice upsert"),
			1 => bob
				.upsert_block(
					"person:bob",
					format!("blk-b-{idx}"),
					"paragraph",
					format!("Bob clause {idx}: retention schedule and user export."),
					(idx as u64) * 10 + 1,
				)
				.expect("bob upsert"),
			_ => agent
				.upsert_block(
					"token:cms_draft_bot",
					format!("blk-ai-{idx}"),
					"paragraph",
					format!("Agent summary {idx}: plain-language policy update."),
					(idx as u64) * 10 + 2,
				)
				.expect("agent upsert"),
		};
		wire_deltas.push(delta.to_bytes(limits).expect("encode CVDL"));
	}

	// Deliver deltas in different orders to verify commutativity and idempotency.
	for bytes in &wire_deltas {
		let decoded = CollabDelta::from_bytes(bytes, limits).expect("decode CVDL");
		alice.apply_delta(&decoded).expect("alice apply");
		bob.apply_delta(&decoded).expect("bob apply");
	}
	for bytes in wire_deltas.iter().rev() {
		let decoded = CollabDelta::from_bytes(bytes, limits).expect("decode CVDL rev");
		agent.apply_delta(&decoded).expect("agent apply");
	}
	let crdt_ms = elapsed_ms(start);

	push_metric(
		metrics,
		"cms.collab_crdt_merge_100.ms",
		"ms",
		"latency",
		"Canvist CRDT 3-peer merge + CVDL codec (100 deltas)",
		crdt_ms,
	);

	// Convergence gate: all three peers must produce byte-identical live blocks.
	let alice_blocks = alice.live_blocks();
	if alice_blocks.len() != CRDT_DELTA_COUNT
		|| alice_blocks != bob.live_blocks()
		|| alice_blocks != agent.live_blocks()
	{
		gate_failures += 1;
	}

	// DecodeLimits gate: oversized payloads must be rejected cleanly.
	let oversized = vec![b'x'; limits.max_delta_bytes + 64];
	if CollabDelta::from_bytes(&oversized, limits).is_ok() {
		gate_failures += 1;
	}

	gate_failures
}

fn bench_search_releases_and_og_cards(metrics: &mut MetricsMap) -> u64 {
	let mut gate_failures = 0u64;

	// 1. TF-IDF full-text search across 200 published entries.
	let origin = MemoryCmsOrigin::new();
	origin.set_clock_ms(BASE_UNIX_MS);
	for idx in 0..SNAPSHOT_SLOTS {
		let body = if idx == 42 {
			"# Instant Zero-Stale Pricing & Canvist Collaboration\nLeptosKit CMS renders sub-millisecond cached pages with live-only pricing slots."
		} else {
			"# Editorial Release Note\nPublish blog posts, changelogs, and legal pages without a code deploy."
		};
		origin
			.publish(
				format!("posts.article-{idx:03}"),
				"en",
				SlotValue::RichText(RichText::from_markdown(body)),
				Actor::System,
				None,
			)
			.expect("publish article");
	}

	let start = Instant::now();
	let index = CmsSearchIndex::from_entries(&origin.list_published());
	let mut top_key = String::new();
	for _ in 0..SEARCH_QUERIES {
		let hits = black_box(index.search("canvist pricing live", Some("en"), Some("posts."), 10));
		if let Some(first) = hits.first() {
			top_key.clone_from(&first.key);
		}
	}
	let search_ms = elapsed_ms(start);

	push_metric(
		metrics,
		"cms.search_tfidf_200.ms",
		"ms",
		"latency",
		"TF-IDF search index build + 100 queries (200 entries)",
		search_ms,
	);
	if top_key != "posts.article-042" {
		gate_failures += 1;
	}

	// 2. Atomic 20-entry Content Release publish + idempotency + atomic rollback.
	let rel_origin = MemoryCmsOrigin::new();
	rel_origin.set_clock_ms(BASE_UNIX_MS);
	for idx in 0..RELEASE_SLOTS {
		rel_origin
			.publish(
				format!("launch.slot.{idx:02}"),
				"en",
				SlotValue::Text(format!("v1-{idx:02}")),
				Actor::System,
				None,
			)
			.expect("seed v1");
	}

	let start = Instant::now();
	let releases = ReleaseManager::new();
	releases
		.create_release("q2-launch", "Q2 Coordinated Launch")
		.expect("create release");
	for idx in 0..RELEASE_SLOTS {
		releases
			.add_change(
				"q2-launch",
				ReleaseChange {
					key: format!("launch.slot.{idx:02}"),
					locale: "en".to_owned(),
					value: SlotValue::Text(format!("v2-{idx:02}")),
					note: None,
				},
			)
			.expect("stage release change");
	}
	let published = releases
		.publish_release(
			&rel_origin,
			"q2-launch",
			&Actor::System,
			BASE_UNIX_MS + 1_000,
		)
		.expect("publish release");
	let idempotent = releases
		.publish_release(
			&rel_origin,
			"q2-launch",
			&Actor::System,
			BASE_UNIX_MS + 2_000,
		)
		.expect("idempotent re-publish");
	let reverted = releases
		.rollback_release(&rel_origin, "q2-launch", &Actor::System)
		.expect("rollback release");
	let release_ms = elapsed_ms(start);

	push_metric(
		metrics,
		"cms.release_atomic_publish_rollback.ms",
		"ms",
		"duration",
		"Atomic 20-entry Content Release publish + rollback",
		release_ms,
	);
	let restored_v1 = rel_origin
		.list_published()
		.iter()
		.all(|entry| matches!(&entry.value, SlotValue::Text(text) if text.starts_with("v1-")));
	if published.len() != RELEASE_SLOTS
		|| !idempotent.is_empty()
		|| reverted != RELEASE_SLOTS
		|| !restored_v1
	{
		gate_failures += 1;
	}

	// 3. Canvist 1200x630 OpenGraph PNG + XML-escaped SVG card rendering.
	let artboard = CanvasArtboard::og_card_template("Acme Blog", "#0f172a", "#2563eb");
	let mut bindings = BTreeMap::new();
	bindings.insert(
		"post.title".to_owned(),
		"Zero-Deploy CMS & <script>Escaping</script>".to_owned(),
	);
	bindings.insert(
		"post.excerpt".to_owned(),
		"Instant SWR caching, Canvist CRDT editing, and MCP automation.".to_owned(),
	);
	bindings.insert("post.author".to_owned(), "Editorial Team".to_owned());
	bindings.insert("site.domain".to_owned(), "blog.acme.com".to_owned());

	let start = Instant::now();
	let mut last_png = Vec::new();
	let mut last_svg = String::new();
	for _ in 0..OG_RENDER_ITERS {
		last_svg = black_box(artboard.render_svg(&bindings));
		last_png = black_box(artboard.render_og_png(1200, 630));
	}
	let og_ms = elapsed_ms(start) / (OG_RENDER_ITERS as f64);

	push_metric(
		metrics,
		"cms.og_card_render_png.ms",
		"ms",
		"duration",
		"Canvist 1200x630 OpenGraph PNG + SVG render (per card)",
		og_ms,
	);
	let valid_png = last_png.starts_with(&[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a]);
	let safe_svg = !last_svg.contains("<script>") && last_svg.contains("&lt;script&gt;");
	if !valid_png || !safe_svg {
		gate_failures += 1;
	}

	gate_failures
}

fn main() {
	let runtime = tokio::runtime::Builder::new_multi_thread()
		.worker_threads(2)
		.enable_all()
		.build()
		.expect("tokio runtime");

	let mut metrics = MetricsMap::new();

	let g_l0 = bench_l0_lookup_and_snapshot(&mut metrics);
	let g_page = bench_page_assembly_and_xss_gate(&mut metrics);
	let g_net = runtime.block_on(bench_terrible_net_swr_live_only_and_singleflight(
		&mut metrics,
	));
	let g_crdt = bench_crdt_collab_merge(&mut metrics);
	let g_ext = bench_search_releases_and_og_cards(&mut metrics);
	let gate_failures = g_l0 + g_page + g_net + g_crdt + g_ext;
	if gate_failures > 0 {
		eprintln!(
			"cms_bench gate failures: l0={g_l0}, page={g_page}, net={g_net}, crdt={g_crdt}, ext={g_ext}"
		);
	}

	push_metric(
		&mut metrics,
		"cms.instant_swr_and_live_only.gate",
		"count",
		"gate",
		"CMS instant-SWR, LiveOnly, CRDT, search, release, OG, and XSS gate failures",
		gate_failures as f64,
	);

	let output = BenchOutput { metrics };
	println!(
		"{}",
		serde_json::to_string_pretty(&output).expect("serialize bench output")
	);
}
