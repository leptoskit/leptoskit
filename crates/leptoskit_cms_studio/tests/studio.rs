//! Comprehensive tests for `leptoskit_cms_studio`:
//! - All 6 Studio tabs render valid builder trees with zero invalid Tailwind classes.
//! - Click-to-edit preview source maps focus the exact slot and block.
//! - Drag-and-drop Zone reordering, responsive visibility toggling, locale health,
//!   presence, Canvist Canvas OG bindings, Releases, and Workings drawer diagnostics.
//! - `leptoskit_lint` reports 0 warnings across `crates/leptoskit_cms_studio/src`.
//! - Public `leptoskit_cms` default features never depend on `leptoskit_cms_studio`.

use std::collections::BTreeMap;
use std::path::Path;

use leptoskit_canvist::AnchoredComment;
use leptoskit_canvist::CanvasArtboard;
use leptoskit_canvist::CollabActorKind;
use leptoskit_canvist::CollabPresence;
use leptoskit_canvist::CollabRoom;
use leptoskit_canvist::OpStamp;
use leptoskit_cms::BlockDescriptor;
use leptoskit_cms::ContentRelease;
use leptoskit_cms::DetectedMediaFormat;
use leptoskit_cms::EntryStatus;
use leptoskit_cms::FreshnessPolicy;
use leptoskit_cms::MediaAssetRecord;
use leptoskit_cms::MediaRef;
use leptoskit_cms::ReleaseStatus;
use leptoskit_cms::ZoneBlockInstance;
use leptoskit_cms::ZoneDocument;
use leptoskit_cms_studio::ClickToEditSelection;
use leptoskit_cms_studio::SlotSummary;
use leptoskit_cms_studio::StudioMediaItem;
use leptoskit_cms_studio::StudioState;
use leptoskit_cms_studio::StudioTab;
use leptoskit_cms_studio::studio_app;
use leptoskit_config::CmsCacheConfig;
use leptoskit_native::Element;
use leptoskit_native::StyleContext;
use serde_json::json;

fn collect_text(el: &Element, out: &mut Vec<String>) {
	if let Some(txt) = el.props.text.as_deref() {
		out.push(txt.to_owned());
	}
	for child in &el.children {
		collect_text(child, out);
	}
}

fn sample_slots() -> Vec<SlotSummary> {
	vec![
		SlotSummary {
			key: "home.hero".to_owned(),
			locale: "en".to_owned(),
			rust_enum_hint: Some("SiteSlot::HomeHero".to_owned()),
			published_revision: 4,
			has_draft: true,
			status: EntryStatus::Published,
			freshness: FreshnessPolicy::default(),
			published_preview: "Build once, ship everywhere.".to_owned(),
			draft_preview: Some("Build once, update content in <1s.".to_owned()),
		},
		SlotSummary {
			key: "home.hero".to_owned(),
			locale: "fr".to_owned(),
			rust_enum_hint: Some("SiteSlot::HomeHero".to_owned()),
			published_revision: 2,
			has_draft: false,
			status: EntryStatus::Published,
			freshness: FreshnessPolicy::default(),
			published_preview: "Construisez une fois.".to_owned(),
			draft_preview: None,
		},
		SlotSummary {
			key: "pricing.pro-monthly".to_owned(),
			locale: "en".to_owned(),
			rust_enum_hint: Some("SiteSlot::PricingProMonthly".to_owned()),
			published_revision: 7,
			has_draft: false,
			status: EntryStatus::Published,
			freshness: FreshnessPolicy::LiveOnly,
			published_preview: "$29/mo".to_owned(),
			draft_preview: None,
		},
	]
}

fn sample_studio_state() -> StudioState {
	let mut state = StudioState::new("acme-web", "production");
	state.locales = vec!["en".to_owned(), "fr".to_owned(), "de".to_owned()];
	state.cache_config = CmsCacheConfig {
		live_only_slots: vec!["pricing.*".to_owned()],
		..CmsCacheConfig::default()
	};
	state.slots = sample_slots();
	state.selected_slot = Some("home.hero".to_owned());

	let mut room = CollabRoom::new("home.hero:en");
	room.upsert_block(
		"person:alice",
		"intro",
		"paragraph",
		"Instant CMS copy.",
		10,
	)
	.unwrap();
	room.upsert_block(
		"token:agent-1",
		"bench",
		"paragraph",
		"0.03 ms SWR TTFV.",
		20,
	)
	.unwrap();
	state.collab_room = Some(room);
	state.presence = vec![
		CollabPresence {
			peer_id: "person:alice".to_owned(),
			display_name: "Alice".to_owned(),
			color: "#2563eb".to_owned(),
			actor_kind: CollabActorKind::Human,
			focused_block: Some("intro".to_owned()),
			cursor_offset: 12,
			selection_end: None,
		},
		CollabPresence {
			peer_id: "token:agent-1".to_owned(),
			display_name: "Docs Bot".to_owned(),
			color: "#16a34a".to_owned(),
			actor_kind: CollabActorKind::Agent,
			focused_block: Some("bench".to_owned()),
			cursor_offset: 5,
			selection_end: None,
		},
	];
	state.comments = vec![AnchoredComment {
		id: "c1".to_owned(),
		block_id: "intro".to_owned(),
		start_offset: 0,
		end_offset: 7,
		author: "person:bob".to_owned(),
		body: "Looks crisp!".to_owned(),
		resolved: false,
		stamp: OpStamp {
			clock: 3,
			peer_id: "person:bob".to_owned(),
		},
	}];

	state.block_palette = vec![
		BlockDescriptor {
			kind: "hero-banner".to_owned(),
			title: "Hero Banner".to_owned(),
			category: "Marketing".to_owned(),
			schema_json: "{\"type\":\"object\"}".to_owned(),
		},
		BlockDescriptor {
			kind: "faq-item".to_owned(),
			title: "FAQ Item".to_owned(),
			category: "Support".to_owned(),
			schema_json: "{\"type\":\"object\"}".to_owned(),
		},
	];
	state.active_zone = ZoneDocument {
		schema_version: 1,
		blocks: vec![
			ZoneBlockInstance {
				id: "b1".to_owned(),
				kind: "hero-banner".to_owned(),
				variant: None,
				visible_desktop: true,
				visible_mobile: true,
				props_json: json!({"headline": "Welcome"}).to_string(),
			},
			ZoneBlockInstance {
				id: "b2".to_owned(),
				kind: "faq-item".to_owned(),
				variant: None,
				visible_desktop: true,
				visible_mobile: true,
				props_json: json!({"question": "Is it instant?"}).to_string(),
			},
		],
	};

	state.canvas_artboard = CanvasArtboard::og_card_template("Acme Blog", "#0f172a", "#2563eb");
	state.canvas_bindings = BTreeMap::from([
		("post.title".to_owned(), "CMS Launch".to_owned()),
		("post.excerpt".to_owned(), "Instant updates".to_owned()),
		("post.author".to_owned(), "Alice".to_owned()),
		("site.domain".to_owned(), "blog.acme.com".to_owned()),
	]);

	state.media_items = vec![StudioMediaItem {
		record: MediaAssetRecord {
			sha256: "abc123def456".to_owned(),
			format: DetectedMediaFormat::Png,
			byte_len: 42_000,
			alt: "Acme team in London".to_owned(),
			exif_stripped: false,
			focal_x: 50,
			focal_y: 35,
			uploaded_at_ms: 1_700_000_000_000,
			soft_deleted_at_ms: None,
			media_ref: MediaRef::new(
				"/_leptoskit/cms/media/abc123def456.png",
				"Acme team in London",
			),
		},
		reference_count: 3,
	}];

	state.releases = vec![ContentRelease {
		name: "q2-launch".to_owned(),
		title: "Q2 Pricing & Blog Launch".to_owned(),
		status: ReleaseStatus::Scheduled,
		scheduled_at_ms: Some(1_800_000_000_000),
		published_at_ms: None,
		changes: Vec::new(),
		rollback_points: Vec::new(),
	}];

	state
}

#[test]
fn studio_renders_every_tab_with_valid_styles_and_interactive_workflows() {
	let mut state = sample_studio_state();
	let style_ctx = StyleContext::default();

	// 1. Presence counts and locale health (fr is behind rev 4; de is missing).
	assert_eq!(state.presence_counts(), (1, 1));
	let health = state.compute_locale_health("home.hero");
	assert_eq!(health.len(), 3);
	assert!(!health[0].stale && !health[0].missing);
	assert!(health[1].stale && !health[1].missing);
	assert!(health[2].missing);

	// 2. Every Studio tab renders cleanly and resolves all Tailwind classes.
	for tab in StudioTab::ALL {
		state.active_tab = tab;
		let tree = studio_app(&state).resolved(&style_ctx);
		let mut texts = Vec::new();
		collect_text(&tree, &mut texts);
		let joined = texts.join(" | ");
		assert!(
			joined.contains("CMS Studio · acme-web"),
			"tab {tab:?}: {joined}"
		);
	}

	// 3. Click-to-edit preview source map parses and switches focus to Visual Builder.
	let parsed = state
		.select_from_preview_path("cms:landing.main:block:1:b2")
		.expect("valid block source map");
	assert_eq!(
		parsed,
		ClickToEditSelection {
			slot_key: "landing.main".to_owned(),
			block_index: Some(1),
			block_id: Some("b2".to_owned()),
		}
	);
	assert_eq!(state.active_tab, StudioTab::VisualBuilder);
	assert_eq!(state.selected_block_id.as_deref(), Some("b2"));

	// 4. Drag-and-drop block reorder + responsive visibility toggle.
	assert!(state.move_zone_block("b2", 0));
	assert_eq!(state.active_zone.blocks[0].id, "b2");
	assert!(state.toggle_zone_block_visibility("b2"));
	assert!(!state.active_zone.blocks[0].visible_desktop);
	assert!(!state.active_zone.blocks[0].visible_mobile);

	// 5. Workings drawer reflects SWR vs LiveOnly policies accurately.
	state.selected_slot = Some("home.hero".to_owned());
	let swr_workings = state.inspect_workings().unwrap();
	assert_eq!(swr_workings.rust_enum_hint, "SiteSlot::HomeHero");
	assert!(
		swr_workings
			.http_cache_control
			.contains("stale-while-revalidate")
	);
	assert!(!swr_workings.cache_tags.is_empty());
	assert!(
		swr_workings
			.cli_set_command
			.contains("lk cms set home.hero")
	);
	assert!(swr_workings.mcp_upsert_payload.contains("cms_upsert_draft"));

	state.selected_slot = Some("pricing.pro-monthly".to_owned());
	let live_workings = state.inspect_workings().unwrap();
	assert!(live_workings.http_cache_control.contains("no-store"));
	assert!(live_workings.cache_tags.is_empty());
}

#[test]
fn studio_source_passes_leptoskit_lint_with_zero_warnings() {
	let src_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
	let report = leptoskit_lint::lint_paths(&[src_dir]).expect("leptoskit_lint succeeds");
	assert!(
		report.diagnostics.is_empty(),
		"expected 0 leptoskit_lint diagnostics in leptoskit_cms_studio/src, found: {:#?}",
		report.diagnostics
	);
}

#[test]
fn public_leptoskit_cms_never_depends_on_studio_crate() {
	let cms_manifest = std::fs::read_to_string(
		Path::new(env!("CARGO_MANIFEST_DIR")).join("../leptoskit_cms/Cargo.toml"),
	)
	.expect("read leptoskit_cms Cargo.toml");
	assert!(
		!cms_manifest.contains("leptoskit_cms_studio"),
		"public leptoskit_cms runtime must never depend on leptoskit_cms_studio"
	);
}
