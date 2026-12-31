//! Comprehensive integration tests covering Phase 0 & Phase 1 production edge cases:
//! - Typed `#[derive(cms::Block)]` allowlisted `Zone` drag-and-drop builder & preview isolation
//! - Atomic Content Releases, UTC scheduled idempotency, and full release rollback
//! - Signed single-use preview tokens, replay protection, and `noindex`/`no-store` headers
//! - Full-text search index ranking & locale/collection filtering
//! - Hardened `MediaPipeline` (magic-byte sniffing, XSS SVG/HTML rejection, JPEG EXIF strip,
//!   and revision-safe reference-counted GC)
//! - Embedded Axum HTTP router + Streamable HTTP MCP `2026-07-28` + Canvist CRDT room merge

use std::sync::Arc;

use leptoskit_cms as cms;
use leptoskit_cms::Actor;
use leptoskit_cms::BlockRegistry;
use leptoskit_cms::CmsBlock as _;
use leptoskit_cms::CmsClient;
use leptoskit_cms::CmsSearchIndex;
use leptoskit_cms::CmsSlotKey as _;
use leptoskit_cms::DEFAULT_GC_GRACE_MS;
use leptoskit_cms::DetectedMediaFormat;
use leptoskit_cms::FreshnessPolicy;
use leptoskit_cms::MediaError;
use leptoskit_cms::MediaPipeline;
use leptoskit_cms::MemoryCmsOrigin;
use leptoskit_cms::PreviewError;
use leptoskit_cms::PreviewScope;
use leptoskit_cms::PreviewSigner;
use leptoskit_cms::ReleaseChange;
use leptoskit_cms::ReleaseManager;
use leptoskit_cms::ReleaseStatus;
use leptoskit_cms::RichText;
use leptoskit_cms::SlotValue;
use leptoskit_cms::ZoneBlockInstance;
use leptoskit_cms::ZoneDocument;
use leptoskit_config::CmsCacheConfig;
use leptoskit_native::StyleContext;
use leptoskit_native::components::Heading;
use leptoskit_native::components::Text;
use leptoskit_native::components::View;
use serde::Deserialize;
use serde::Serialize;

#[derive(Clone, Copy, Debug, PartialEq, Eq, cms::Slots)]
enum PageZones {
	#[cms(key = "landing.main")]
	Main,
}

#[derive(Debug, Clone, Serialize, Deserialize, cms::Block)]
#[cms(kind = "hero-banner", title = "Hero Banner", category = "Marketing")]
struct HeroBannerBlock {
	headline: String,
	cta: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, cms::Block)]
#[cms(kind = "faq-item", title = "FAQ Item", category = "Support")]
struct FaqItemBlock {
	question: String,
	answer: String,
}

fn collect_text(el: &leptoskit_native::Element, out: &mut Vec<String>) {
	if let Some(txt) = el.props.text.as_deref() {
		out.push(txt.to_owned());
	}
	for child in &el.children {
		collect_text(child, out);
	}
}

#[test]
fn typed_blocks_zone_reorder_allowlist_and_preview_source_maps() {
	assert_eq!(HeroBannerBlock::KIND, "hero-banner");
	assert_eq!(HeroBannerBlock::CATEGORY, "Marketing");
	assert!(HeroBannerBlock::SCHEMA_JSON.contains("\"headline\""));

	let mut registry = BlockRegistry::new();
	registry
		.register::<HeroBannerBlock, _>(|b| {
			View()
				.class("gap-2")
				.child(Heading(1, b.headline).class("text-3xl font-bold"))
				.child(Text(b.cta).class("text-base"))
		})
		.register::<FaqItemBlock, _>(|b| {
			View()
				.class("gap-1")
				.child(Heading(3, b.question).class("text-lg font-semibold"))
				.child(Text(b.answer).class("text-sm"))
		});

	let mut doc = ZoneDocument {
		schema_version: 1,
		blocks: vec![
			ZoneBlockInstance {
				id: "sec-1".to_owned(),
				kind: "hero-banner".to_owned(),
				variant: None,
				visible_desktop: true,
				visible_mobile: true,
				props_json: r#"{"headline":"Build Faster","cta":"Start Now"}"#.to_owned(),
			},
			ZoneBlockInstance {
				id: "sec-evil".to_owned(),
				kind: "unregistered-script-widget".to_owned(),
				variant: None,
				visible_desktop: true,
				visible_mobile: true,
				props_json: r#"{"js":"alert(1)"}"#.to_owned(),
			},
			ZoneBlockInstance {
				id: "sec-2".to_owned(),
				kind: "faq-item".to_owned(),
				variant: None,
				visible_desktop: true,
				visible_mobile: true,
				props_json: r#"{"question":"Fast?","answer":"Instant SWR."}"#.to_owned(),
			},
		],
	};

	// Drag-and-drop reorder moves FAQ above Hero.
	assert!(doc.move_block(2, 0));
	assert_eq!(doc.blocks[0].id, "sec-2");

	let origin = Arc::new(MemoryCmsOrigin::new());
	let entry = origin
		.publish(
			PageZones::Main.key(),
			"en",
			doc.to_slot_value().unwrap(),
			Actor::System,
			None,
		)
		.unwrap();
	let client = CmsClient::new(origin, CmsCacheConfig::default());
	client.seed_entry(entry, FreshnessPolicy::default());

	// Public render omits preview markers and silently skips unregistered widget.
	let public_tree = cms::Zone(PageZones::Main)
		.fallback(|| Text("Fallback"))
		.render_instant(&client, "en", &registry);
	let _ = public_tree.resolved(&StyleContext::default());
	let mut public_texts = Vec::new();
	collect_text(&public_tree, &mut public_texts);
	assert_eq!(public_texts[0], "Fast?");
	assert!(public_texts.contains(&"Build Faster".to_owned()));
	assert!(!public_texts.iter().any(|t| t.starts_with("cms:")));
	assert!(!public_texts.iter().any(|t| t.contains("alert")));

	// Preview mode emits click-to-edit source map paths.
	let preview_tree = cms::Zone(PageZones::Main)
		.preview_mode(true)
		.fallback(|| Text("Fallback"))
		.render_instant(&client, "en", &registry);
	let mut preview_texts = Vec::new();
	collect_text(&preview_tree, &mut preview_texts);
	assert!(
		preview_texts
			.iter()
			.any(|t| t == "cms:landing.main:block:0:sec-2")
	);
}

#[test]
fn content_releases_preview_schedule_idempotently_and_roll_back_atomically() {
	let origin = MemoryCmsOrigin::new();
	origin
		.publish(
			"home.hero",
			"en",
			SlotValue::Text("Q1 Hero".to_owned()),
			Actor::System,
			None,
		)
		.unwrap();

	let releases = ReleaseManager::new();
	releases
		.create_release("q2-launch", "Q2 Pricing & Copy Launch")
		.unwrap();
	releases
		.add_change(
			"q2-launch",
			ReleaseChange {
				key: "home.hero".to_owned(),
				locale: "en".to_owned(),
				value: SlotValue::Text("Q2 Hero".to_owned()),
				note: None,
			},
		)
		.unwrap();
	releases
		.add_change(
			"q2-launch",
			ReleaseChange {
				key: "legal.q2-addendum".to_owned(),
				locale: "en".to_owned(),
				value: SlotValue::Text("New Q2 terms".to_owned()),
				note: None,
			},
		)
		.unwrap();

	// Preview overlay sees Q2 changes while live origin stays on Q1.
	let overlay = releases.preview_overlay(&origin, "q2-launch").unwrap();
	assert_eq!(
		overlay.get(&("home.hero".to_owned(), "en".to_owned())),
		Some(&SlotValue::Text("Q2 Hero".to_owned()))
	);
	assert_eq!(origin.list_published().len(), 1);

	// Schedule for UTC timestamp 2_000; firing at 1_500 does nothing; firing at 2_000 fires ONCE.
	releases.schedule_release("q2-launch", 2_000).unwrap();
	assert!(
		releases
			.execute_due_releases(&origin, 1_500)
			.unwrap()
			.is_empty()
	);
	assert_eq!(
		releases.execute_due_releases(&origin, 2_000).unwrap(),
		vec!["q2-launch".to_owned()]
	);
	// Second run is strictly idempotent (never double-publishes).
	assert!(
		releases
			.execute_due_releases(&origin, 2_100)
			.unwrap()
			.is_empty()
	);
	assert_eq!(origin.list_published().len(), 2);

	// Atomic rollback restores Q1 Hero AND removes newly created legal.q2-addendum.
	let reverted = releases
		.rollback_release(
			&origin,
			"q2-launch",
			&Actor::Human {
				id: "ops".to_owned(),
			},
		)
		.unwrap();
	assert_eq!(reverted, 2);
	assert_eq!(origin.list_published().len(), 1);
	assert_eq!(
		origin.list_published()[0].value,
		SlotValue::Text("Q1 Hero".to_owned())
	);
	assert_eq!(
		releases.list_releases()[0].status,
		ReleaseStatus::RolledBack
	);
}

#[test]
fn signed_preview_tokens_reject_tampering_expiry_and_replay_and_emit_isolation_headers() {
	let signer = PreviewSigner::new(b"super-secret-cms-preview-key-32b");
	let scope = PreviewScope {
		space: "acme".to_owned(),
		env: "production".to_owned(),
		key: Some("legal.privacy".to_owned()),
		release: None,
	};

	let token = signer.mint_token(scope.clone(), "nonce-001", 10_000, 60_000);
	// Tampered token fails HMAC check.
	let mut tampered = token.clone();
	tampered.push('a');
	assert_eq!(
		signer.redeem_once(&tampered, 15_000),
		Err(PreviewError::InvalidSignature)
	);
	// Expired token fails expiry check.
	assert_eq!(
		signer.redeem_once(&token, 90_000),
		Err(PreviewError::Expired)
	);
	// Valid token succeeds once, then replay is rejected.
	let session = signer.redeem_once(&token, 15_000).unwrap();
	assert_eq!(session.scope, scope);
	assert_eq!(
		signer.redeem_once(&token, 15_001),
		Err(PreviewError::Replayed)
	);

	let headers = PreviewSigner::isolation_headers();
	assert!(
		headers
			.iter()
			.any(|(k, v)| *k == "Cache-Control" && v.contains("no-store"))
	);
	assert!(
		headers
			.iter()
			.any(|(k, v)| *k == "X-Robots-Tag" && v.contains("noindex"))
	);
	let cookie = PreviewSigner::format_cookie_header("s1", 900, true);
	assert!(cookie.contains("HttpOnly"));
	assert!(cookie.contains("SameSite=Lax"));
	assert!(cookie.contains("Secure"));
}

#[test]
fn media_pipeline_blocks_xss_strips_exif_and_protects_historical_revision_references() {
	let media = MediaPipeline::new(1024 * 1024, true, "/_leptoskit/cms/media");

	// Reject XSS SVG and disguised HTML payloads.
	assert_eq!(
		media.upload(b"<svg onload=alert(1)></svg>", "Evil", 1),
		Err(MediaError::UnsafeMarkupRejected)
	);
	assert_eq!(
		media.upload(b"<html><script>steal()</script></html>", "Fake PNG", 1),
		Err(MediaError::UnsafeMarkupRejected)
	);
	assert_eq!(
		media.upload(b"not an image at all", "Bad", 1),
		Err(MediaError::UnsupportedOrDisguised)
	);

	// Valid JPEG with APP1 EXIF segment (GPS coordinates) is stripped cleanly.
	let mut jpeg_with_exif = vec![0xFF, 0xD8, 0xFF, 0xE1, 0x00, 0x0A];
	jpeg_with_exif.extend_from_slice(b"ExifGPS!");
	jpeg_with_exif.extend_from_slice(&[0xFF, 0xDA, 0x00, 0x02, 0xFF, 0xD9]);
	let jpg_rec = media.upload(&jpeg_with_exif, "Office photo", 100).unwrap();
	assert_eq!(jpg_rec.format, DetectedMediaFormat::Jpeg);
	assert!(jpg_rec.exif_stripped);
	let (_, cleaned_bytes) = media.get_blob(&jpg_rec.sha256).unwrap();
	assert!(!cleaned_bytes.windows(4).any(|w| w == b"Exif"));

	// Valid PNG stored and referenced in revision 1, then replaced in revision 2.
	let png_bytes = b"\x89PNG\r\n\x1a\n\x00\x00\x00\x0dIHDR";
	let png1 = media.upload(png_bytes, "Hero v1", 100).unwrap();
	let origin = MemoryCmsOrigin::new();
	origin
		.publish(
			"about.photo",
			"en",
			SlotValue::Image(png1.media_ref.clone()),
			Actor::System,
			None,
		)
		.unwrap();
	// Replace live image with text in revision 2; revision 1 STILL references png1!
	origin
		.publish(
			"about.photo",
			"en",
			SlotValue::Text("No photo".to_owned()),
			Actor::System,
			None,
		)
		.unwrap();

	// Reference-counted GC MUST refuse deleting png1 because rollback to rev 1 needs it!
	assert!(matches!(
		media.soft_delete_if_unreferenced(&png1.sha256, &origin, 200),
		Err(MediaError::StillReferenced(_, 1))
	));

	// Unreferenced jpg_rec CAN be soft-deleted, survives during grace period, and is collected after grace.
	media
		.soft_delete_if_unreferenced(&jpg_rec.sha256, &origin, 1_000)
		.unwrap();
	assert!(
		media
			.collect_garbage(&origin, 1_000 + 500, DEFAULT_GC_GRACE_MS)
			.is_empty()
	);
	let collected =
		media.collect_garbage(&origin, 1_000 + DEFAULT_GC_GRACE_MS, DEFAULT_GC_GRACE_MS);
	assert_eq!(collected, vec![jpg_rec.sha256]);
}

#[test]
fn search_index_ranks_relevant_published_entries_with_locale_and_prefix_filters() {
	let origin = MemoryCmsOrigin::new();
	origin
		.publish(
			"posts:instant-swr",
			"en",
			SlotValue::RichText(RichText::from_markdown(
				"# Instant SWR Caching\nRender CMS pages in microseconds even offline.",
			)),
			Actor::System,
			None,
		)
		.unwrap();
	origin
		.publish(
			"posts:instant-swr",
			"fr",
			SlotValue::RichText(RichText::from_markdown(
				"# Cache SWR instantane\nRendu rapide hors ligne.",
			)),
			Actor::System,
			None,
		)
		.unwrap();
	origin
		.publish(
			"legal.privacy",
			"en",
			SlotValue::Text("We protect your privacy.".to_owned()),
			Actor::System,
			None,
		)
		.unwrap();

	let idx = CmsSearchIndex::from_entries(&origin.list_published());
	let hits = idx.search("instant offline", Some("en"), Some("posts:"), 10);
	assert_eq!(hits.len(), 1);
	assert_eq!(hits[0].key, "posts:instant-swr");
	assert_eq!(hits[0].locale, "en");
}

#[cfg(feature = "server")]
fn build_test_server_state() -> (leptoskit_cms::CmsServerState, String) {
	let origin = Arc::new(MemoryCmsOrigin::new());
	origin
		.publish(
			"home.hero",
			"en",
			SlotValue::Text("Live Hero".to_owned()),
			Actor::System,
			None,
		)
		.unwrap();
	origin
		.publish(
			"pricing.pro-monthly",
			"en",
			SlotValue::Text("$29/mo".to_owned()),
			Actor::System,
			None,
		)
		.unwrap();

	let cache_cfg = CmsCacheConfig {
		live_only_slots: vec!["pricing.*".to_owned()],
		..CmsCacheConfig::default()
	};
	let state = leptoskit_cms::CmsServerState::new(
		origin,
		cache_cfg,
		b"test-preview-secret-key",
		"https://acme.com",
	);
	let png_rec = state
		.media
		.upload(b"\x89PNG\r\n\x1a\n\x00\x00\x00\x0dIHDR", "Logo", 100)
		.unwrap();
	(state, png_rec.sha256)
}

#[cfg(feature = "server")]
#[tokio::test]
async fn axum_http_serves_etag_live_only_media_and_redirects() {
	use axum::body::Body;
	use axum::http::Request;
	use axum::http::StatusCode;
	use leptoskit_cms::cms_router;
	use leptoskit_cms::resolve_redirect_response;
	use tower::ServiceExt as _;

	let (state, png_sha) = build_test_server_state();
	let app = cms_router("/_leptoskit/cms", state);

	// 1. SWR slot returns ETag + Cache-Tag + stale-while-revalidate, then 304 Not Modified.
	let resp = app
		.clone()
		.oneshot(
			Request::builder()
				.uri("/_leptoskit/cms/api/slots/home.hero?locale=en")
				.body(Body::empty())
				.unwrap(),
		)
		.await
		.unwrap();
	assert_eq!(resp.status(), StatusCode::OK);
	let etag = resp
		.headers()
		.get("etag")
		.unwrap()
		.to_str()
		.unwrap()
		.to_owned();
	assert!(resp.headers().contains_key("cache-tag"));
	assert!(
		resp.headers()
			.get("cache-control")
			.unwrap()
			.to_str()
			.unwrap()
			.contains("stale-while-revalidate")
	);

	let resp_304 = app
		.clone()
		.oneshot(
			Request::builder()
				.uri("/_leptoskit/cms/api/slots/home.hero?locale=en")
				.header("if-none-match", &etag)
				.body(Body::empty())
				.unwrap(),
		)
		.await
		.unwrap();
	assert_eq!(resp_304.status(), StatusCode::NOT_MODIFIED);

	// 2. LiveOnly pricing slot emits no-store and zero Cache-Tag.
	let live_resp = app
		.clone()
		.oneshot(
			Request::builder()
				.uri("/_leptoskit/cms/api/slots/pricing.pro-monthly?locale=en")
				.body(Body::empty())
				.unwrap(),
		)
		.await
		.unwrap();
	assert_eq!(live_resp.status(), StatusCode::OK);
	assert!(
		live_resp
			.headers()
			.get("cache-control")
			.unwrap()
			.to_str()
			.unwrap()
			.contains("no-store")
	);
	assert!(!live_resp.headers().contains_key("cache-tag"));

	// 3. Media asset serves nosniff + sandbox CSP.
	let media_resp = app
		.oneshot(
			Request::builder()
				.uri(format!("/_leptoskit/cms/media/{png_sha}.png"))
				.body(Body::empty())
				.unwrap(),
		)
		.await
		.unwrap();
	assert_eq!(media_resp.status(), StatusCode::OK);
	assert_eq!(
		media_resp.headers().get("x-content-type-options").unwrap(),
		"nosniff"
	);
	assert_eq!(
		media_resp.headers().get("content-security-policy").unwrap(),
		"default-src 'none'; sandbox"
	);

	// 4. Redirect helper emits 301 Moved Permanently.
	let mut redirects = cms::RedirectTable::default();
	redirects
		.add_redirect("/old-post", "/posts/new-post")
		.unwrap();
	let redir = resolve_redirect_response(&redirects, "/old-post").unwrap();
	assert_eq!(redir.status(), StatusCode::MOVED_PERMANENTLY);
	assert_eq!(redir.headers().get("location").unwrap(), "/posts/new-post");
}

#[cfg(feature = "server")]
#[tokio::test]
async fn streamable_http_mcp_2026_07_28_merges_crdt_and_mints_single_use_preview() {
	use axum::body::Body;
	use axum::http::Request;
	use axum::http::StatusCode;
	use http_body_util::BodyExt as _;
	use leptoskit_cms::MCP_PROTOCOL_VERSION;
	use leptoskit_cms::cms_router;
	use serde_json::Value;
	use serde_json::json;
	use tower::ServiceExt as _;

	let (state, _) = build_test_server_state();
	state
		.merge_draft_into_room(leptoskit_cms::RoomDraftPatch {
			key: "posts:launch",
			locale: "en",
			peer_id: "person:alice",
			block_id: "human-intro",
			markdown_text: "Alice wrote the intro paragraph.",
			order_key: 10,
			actor: Actor::Human {
				id: "alice".to_owned(),
			},
			note: None,
		})
		.unwrap();
	let app = cms_router("/_leptoskit/cms", state);

	// 1. Initialize Streamable HTTP MCP 2026-07-28.
	let mcp_init = app
		.clone()
		.oneshot(
			Request::builder()
				.method("POST")
				.uri("/_leptoskit/cms/mcp")
				.header("content-type", "application/json")
				.body(Body::from(
					json!({"jsonrpc":"2.0","id":1,"method":"initialize"}).to_string(),
				))
				.unwrap(),
		)
		.await
		.unwrap();
	assert_eq!(mcp_init.status(), StatusCode::OK);
	assert_eq!(
		mcp_init.headers().get("mcp-protocol-version").unwrap(),
		MCP_PROTOCOL_VERSION
	);

	// 2. AI agent draft upsert merges via Canvist CRDT room, preserving Alice's paragraph.
	let mcp_upsert = app
		.clone()
		.oneshot(
			Request::builder()
				.method("POST")
				.uri("/_leptoskit/cms/mcp")
				.header("content-type", "application/json")
				.body(Body::from(
					json!({
						"jsonrpc":"2.0",
						"id":2,
						"method":"tools/call",
						"params":{
							"name":"cms_upsert_draft",
							"arguments":{
								"key":"posts:launch",
								"block_id":"agent-body",
								"order_key":20,
								"markdown":"AI agent added performance benchmarks."
							}
						}
					})
					.to_string(),
				))
				.unwrap(),
		)
		.await
		.unwrap();
	let bytes = mcp_upsert.into_body().collect().await.unwrap().to_bytes();
	let parsed: Value = serde_json::from_slice(&bytes).unwrap();
	let text = parsed["result"]["content"][0]["text"].as_str().unwrap();
	assert!(text.contains("Alice wrote the intro paragraph."));
	assert!(text.contains("AI agent added performance benchmarks."));

	// 3. Mint preview URL over MCP, redeem once (200 + noindex + Set-Cookie), replay fails (401).
	let mcp_prev = app
		.clone()
		.oneshot(
			Request::builder()
				.method("POST")
				.uri("/_leptoskit/cms/mcp")
				.header("content-type", "application/json")
				.body(Body::from(
					json!({
						"jsonrpc":"2.0",
						"id":3,
						"method":"tools/call",
						"params":{"name":"cms_create_preview_url","arguments":{"key":"posts:launch"}}
					})
					.to_string(),
				))
				.unwrap(),
		)
		.await
		.unwrap();
	let prev_bytes = mcp_prev.into_body().collect().await.unwrap().to_bytes();
	let prev_json: Value = serde_json::from_slice(&prev_bytes).unwrap();
	let inner: Value =
		serde_json::from_str(prev_json["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
	let preview_url = inner["preview_url"].as_str().unwrap();
	let path_and_query = preview_url.strip_prefix("https://acme.com").unwrap();

	let p1 = app
		.clone()
		.oneshot(
			Request::builder()
				.uri(path_and_query)
				.body(Body::empty())
				.unwrap(),
		)
		.await
		.unwrap();
	assert_eq!(p1.status(), StatusCode::OK);
	assert!(p1.headers().contains_key("set-cookie"));
	assert_eq!(
		p1.headers().get("x-robots-tag").unwrap(),
		"noindex, nofollow"
	);

	let p2 = app
		.oneshot(
			Request::builder()
				.uri(path_and_query)
				.body(Body::empty())
				.unwrap(),
		)
		.await
		.unwrap();
	assert_eq!(p2.status(), StatusCode::UNAUTHORIZED);
}
