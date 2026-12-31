//! End-to-end integration tests covering:
//! - `#[derive(cms::Slots)]`, `#[derive(cms::Document)]`, `#[derive(cms::Collection)]`
//! - Pure zero-editor-Wasm UI views (`RichTextView`, `Slot`, `ImageSlot`, `Region`,
//!   `DocumentView`, `LoadingState`, `DelayedLoading`) + XSS URL sanitization
//! - Editorial workflow gates (`require_review_for`, `allow_agent_publish = false`)
//! - Multi-locale fallback (`fr` -> `en`), durable `FileCmsOrigin`, `RedirectTable`
//!   chain flattening & cycle rejection, and RSS / sitemap / `llms.txt` generation
//! - Parity check against real `leptoskit_lint::lint_paths`!

use std::sync::Arc;

use leptoskit_cms as cms;
use leptoskit_cms::Actor;
use leptoskit_cms::CmsClient;
use leptoskit_cms::CmsCollection as _;
use leptoskit_cms::CmsDocument as _;
use leptoskit_cms::CmsError;
use leptoskit_cms::CmsSlotKey as _;
use leptoskit_cms::Date;
use leptoskit_cms::EntryStatus;
use leptoskit_cms::FileCmsOrigin;
use leptoskit_cms::FreshnessPolicy;
use leptoskit_cms::LiveRead;
use leptoskit_cms::MediaRef;
use leptoskit_cms::MemoryCmsOrigin;
use leptoskit_cms::RedirectTable;
use leptoskit_cms::RichBlock;
use leptoskit_cms::RichText;
use leptoskit_cms::SiteFeedItem;
use leptoskit_cms::SlotValue;
use leptoskit_cms::Slug;
use leptoskit_cms::TextRun;
use leptoskit_cms::is_safe_url;
use leptoskit_cms::render_llms_txt;
use leptoskit_cms::render_rss_xml;
use leptoskit_cms::render_sitemap_xml;
use leptoskit_config::CmsCacheConfig;
use leptoskit_config::CmsConfig;
use leptoskit_native::components::DelayedLoading;
use leptoskit_native::components::Heading;
use leptoskit_native::components::LoadingState;
use leptoskit_native::components::SkeletonText;
use leptoskit_native::components::Text;
use leptoskit_native::components::View;
use serde::Deserialize;
use serde::Serialize;

#[derive(Clone, Copy, Debug, PartialEq, Eq, cms::Slots)]
enum SiteSlots {
	#[cms(
		key = "about.office-photo",
		fallback = "/assets/office.webp",
		kind = "image"
	)]
	AboutOfficePhoto,
	#[cms(key = "site.announcement", kind = "region")]
	SiteAnnouncement,
	#[cms(key = "pricing.pro-monthly", freshness = "live-only")]
	PricingProMonthly,
	#[cms(
		key = "home.legacy-banner",
		deprecated = "Migrate to SiteSlots::SiteAnnouncement"
	)]
	LegacyBanner,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, cms::Document)]
#[cms(singleton, slug = "privacy-policy", title = "Privacy Policy")]
struct PrivacyPolicy {
	effective_date: Date,
	summary: String,
	body: RichText,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, cms::Collection)]
#[cms(
	slug = "posts",
	title = "Blog Posts",
	route = "/posts/{slug}",
	localized
)]
struct BlogPost {
	#[cms(required, max_len = 140)]
	title: String,
	#[cms(slug_from = "title", unique, auto_redirect_on_rename)]
	slug: Slug,
	excerpt: String,
	published_at: Date,
	body: RichText,
}

#[test]
fn derive_macros_emit_exact_descriptors_and_metadata() {
	assert_eq!(SiteSlots::ALL_SLOTS.len(), 4);
	assert_eq!(SiteSlots::AboutOfficePhoto.key(), "about.office-photo");
	assert_eq!(
		SiteSlots::AboutOfficePhoto.fallback(),
		Some("/assets/office.webp")
	);
	assert_eq!(
		SiteSlots::PricingProMonthly.freshness(),
		FreshnessPolicy::LiveOnly
	);
	assert_eq!(
		SiteSlots::LegacyBanner.deprecated(),
		Some("Migrate to SiteSlots::SiteAnnouncement")
	);

	assert_eq!(PrivacyPolicy::SLUG, "privacy-policy");
	assert_eq!(PrivacyPolicy::TITLE, "Privacy Policy");
	const { assert!(PrivacyPolicy::SINGLETON) };

	assert_eq!(BlogPost::SLUG, "posts");
	assert_eq!(BlogPost::ROUTE, Some("/posts/{slug}"));
	const { assert!(BlogPost::LOCALIZED) };
	assert_eq!(
		Slug::from_title("Hello, LeptosKit CMS!").as_str(),
		"hello-leptoskit-cms"
	);
}

#[test]
fn rich_text_and_views_sanitize_urls_and_resolve_tailwind_without_panicking() {
	assert!(is_safe_url("https://leptoskit.dev/docs"));
	assert!(is_safe_url("/privacy-policy"));
	assert!(is_safe_url("mailto:hello@leptoskit.dev"));
	assert!(!is_safe_url("javascript:alert(1)"));
	assert!(!is_safe_url("JAVASCRIPT:alert(1)"));
	assert!(!is_safe_url("data:text/html,<script>alert(1)</script>"));
	assert!(!is_safe_url("//evil.example/phish"));

	let doc = RichText {
		schema_version: 1,
		blocks: vec![
			RichBlock::Heading {
				level: 1,
				text: "Privacy Policy".to_owned(),
			},
			RichBlock::Paragraph {
				runs: vec![
					TextRun::link("Safe Docs", "https://leptoskit.dev"),
					TextRun::link("Blocked XSS", "javascript:alert(1)"),
				],
			},
			RichBlock::Image(MediaRef::new("/assets/office.webp", "Studio workspace")),
		],
	};

	let rich_el = cms::RichTextView(&doc);
	// Confirm the unsafe link degraded to plain Text, while the safe link remained a link.
	let mut link_urls = Vec::new();
	fn collect_links(el: &leptoskit_native::Element, out: &mut Vec<String>) {
		if let Some(href) = el.props.href() {
			out.push(href.to_owned());
		}
		for child in &el.children {
			collect_links(child, out);
		}
	}
	collect_links(&rich_el, &mut link_urls);
	assert_eq!(link_urls, vec!["https://leptoskit.dev".to_owned()]);

	// Verify DelayedLoading, LoadingState, ImageSlot, Region, Slot, and DocumentView
	// all build and compile their Tailwind classes cleanly with zero panics!
	let origin = Arc::new(MemoryCmsOrigin::new());
	let client = CmsClient::new(origin, CmsCacheConfig::default());

	let page = View()
		.class("mx-auto max-w-3xl gap-6 px-6 py-12")
		.child(
			cms::Region(SiteSlots::SiteAnnouncement)
				.empty_if_unpublished()
				.render_instant(&client, "en"),
		)
		.child(
			cms::ImageSlot(SiteSlots::AboutOfficePhoto)
				.accessibility_label("Office")
				.class("w-full rounded-xl")
				.render_instant(&client, "en"),
		)
		.child(
			cms::Slot::<String>(SiteSlots::PricingProMonthly)
				.pending_after_ms(200, || SkeletonText(1))
				.unavailable(|| Text("Live price unavailable").class("text-sm text-slate-500"))
				.render_instant(&client, "en", |p| Text(p).class("text-2xl font-bold")),
		)
		.child(DelayedLoading(200, LoadingState("Checking live rate")))
		.child(
			cms::DocumentView::<PrivacyPolicy>::new()
				.fallback(|| PrivacyPolicy {
					effective_date: Date::from_ymd(2026, 1, 1),
					summary: "Compiled fallback".to_owned(),
					body: RichText::from_markdown("# Privacy\n- Zero tracking"),
				})
				.render_instant(&client, "en", |p| {
					View()
						.class("gap-3")
						.child(Heading(1, p.summary).class("text-xl font-semibold"))
						.child(cms::RichTextView(&p.body))
				}),
		);

	// Resolving styles validates every Tailwind utility in the entire tree.
	let _ = page.resolved(&leptoskit_native::StyleContext::default());

	// Also verify `render_live(Unavailable)` for LiveOnly slot renders unavailable text.
	let unavail = cms::Slot::<String>(SiteSlots::PricingProMonthly)
		.unavailable(|| Text("Live price unavailable"))
		.render_live(LiveRead::Unavailable("offline".to_owned()), Text);
	assert_eq!(
		unavail.props.text.as_deref(),
		Some("Live price unavailable")
	);
}

#[tokio::test]
async fn workflow_gates_locale_fallback_durable_file_store_redirects_and_feeds() {
	let cfg = CmsConfig {
		locales: vec!["en".to_owned(), "fr".to_owned()],
		default_locale: "en".to_owned(),
		workflow: leptoskit_config::CmsWorkflowConfig {
			require_review_for: vec!["privacy-policy".to_owned()],
			allow_agent_publish: false,
		},
		..CmsConfig::default()
	};

	let tmp =
		std::env::temp_dir().join(format!("leptoskit-cms-file-origin-{}", std::process::id()));
	let _ = std::fs::remove_dir_all(&tmp);
	let store_path = tmp.join("cms-store.json");

	let file_store = FileCmsOrigin::open(&store_path, &cfg).expect("open store");

	// 1. AI agent cannot publish directly when `allow_agent_publish = false`,
	//    but their edit is safely preserved as an `InReview` draft.
	let agent_err = file_store
		.publish(
			"privacy-policy",
			"en",
			SlotValue::Text("Agent updated privacy policy".to_owned()),
			Actor::Agent {
				token_id: "tok-agent-1".to_owned(),
			},
			Some("Clarified cookie retention".to_owned()),
		)
		.unwrap_err();
	assert!(matches!(agent_err, CmsError::AgentPublishDenied));
	let pending_draft = file_store
		.memory()
		.draft("privacy-policy", "en")
		.expect("agent draft preserved");
	assert_eq!(pending_draft.status, EntryStatus::InReview);

	// 2. Unreviewed human publish to `privacy-policy` also stops at review gate.
	let review_err = file_store
		.publish(
			"privacy-policy",
			"en",
			SlotValue::Text("Human v1".to_owned()),
			Actor::Human {
				id: "writer-1".to_owned(),
			},
			None,
		)
		.unwrap_err();
	assert!(matches!(review_err, CmsError::ReviewRequired { .. }));

	// 3. Human reviewer approves and publishes `en` revision; `fr` falls back to `en`
	//    until translated.
	file_store
		.memory()
		.publish_reviewed(
			"privacy-policy",
			"en",
			SlotValue::Text("Approved English Policy".to_owned()),
			Actor::Human {
				id: "legal-reviewer".to_owned(),
			},
			Some("Approved".to_owned()),
		)
		.expect("approved publish");
	file_store.flush().expect("flush");

	// Re-open from disk to prove durable restart persistence!
	let reopened = Arc::new(FileCmsOrigin::open(&store_path, &cfg).expect("reopen"));
	let client = CmsClient::new(Arc::clone(&reopened), CmsCacheConfig::default());
	match client
		.read_key_live("privacy-policy", "fr", FreshnessPolicy::default())
		.await
	{
		LiveRead::Fresh(cached) => {
			assert_eq!(cached.entry.locale, "en");
			assert_eq!(
				cached.entry.value,
				SlotValue::Text("Approved English Policy".to_owned())
			);
		}
		other => panic!("expected en fallback for fr, got {other:?}"),
	}

	// 4. Redirect table flattens chains and rejects cycles.
	let mut redirects = RedirectTable::default();
	redirects.add_redirect("/posts/v1", "/posts/v2").unwrap();
	redirects.add_redirect("/posts/v2", "/posts/v3").unwrap();
	assert_eq!(redirects.resolve("/posts/v1"), Some("/posts/v3"));
	assert_eq!(redirects.resolve("/posts/v2"), Some("/posts/v3"));
	assert!(redirects.add_redirect("/posts/v3", "/posts/v1").is_err());

	// 5. Site feed generators emit valid RSS, sitemap, and llms.txt.
	let items = vec![SiteFeedItem {
		title: "Instant CMS in Rust & Wasm".to_owned(),
		path: "/posts/instant-cms".to_owned(),
		summary: "Zero-latency SWR & strict live-only pricing.".to_owned(),
		published_on: Date::from_ymd(2026, 12, 30),
		locale: "en".to_owned(),
	}];
	let rss = render_rss_xml("Acme Blog", "https://blog.acme.com", "Engineering", &items);
	let sitemap = render_sitemap_xml("https://blog.acme.com", &items);
	let llms = render_llms_txt("Acme Blog", "https://blog.acme.com", "Engineering", &items);
	assert!(rss.contains("Instant CMS in Rust &amp; Wasm"));
	assert!(sitemap.contains("https://blog.acme.com/posts/instant-cms"));
	assert!(
		llms.contains("- [Instant CMS in Rust & Wasm](https://blog.acme.com/posts/instant-cms)")
	);

	let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn real_leptoskit_lint_passes_zero_warnings_on_cms_runtime_patterns() {
	let tmp =
		std::env::temp_dir().join(format!("leptoskit-cms-lint-parity-{}", std::process::id()));
	let _ = std::fs::remove_dir_all(&tmp);
	std::fs::create_dir_all(tmp.join("src")).unwrap();
	std::fs::write(
		tmp.join("leptoskit.toml"),
		"[cms]\nmode = \"auto\"\nstrict_keys = true\n\n[cms.cache]\nlive_only_slots = [\"pricing.*\"]\n",
	)
	.unwrap();
	std::fs::write(
		tmp.join("src/lib.rs"),
		r#"
use leptoskit::prelude::*;
use leptoskit_cms as cms;

#[derive(Clone, Copy, Debug, PartialEq, Eq, cms::Slots)]
pub enum AppSlots {
	#[cms(key = "about.office-photo", fallback = "/assets/office.webp")]
	AboutOfficePhoto,
	#[cms(key = "pricing.pro-monthly", freshness = "live-only")]
	PricingProMonthly,
}

#[component]
pub fn AboutPage() -> Element {
	View()
		.class("gap-6 p-6")
		.child(
			cms::ImageSlot(AppSlots::AboutOfficePhoto)
				.accessibility_label("Studio office")
				.class("w-full rounded-xl"),
		)
		.child(
			cms::Slot::<String>(AppSlots::PricingProMonthly)
				.pending_after_ms(200, || SkeletonText(1))
				.unavailable(|| Text("Live price unavailable"))
				.render(|price| Text(price).class("text-2xl font-bold")),
		)
}
"#,
	)
	.unwrap();

	let report = leptoskit_lint::lint_paths(std::slice::from_ref(&tmp)).expect("lint");
	let _ = std::fs::remove_dir_all(&tmp);
	assert!(
		report.diagnostics.is_empty(),
		"expected zero lint diagnostics, got: {:#?}",
		report.diagnostics
	);
}
