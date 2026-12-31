//! Tests for the four CMS lint rules:
//! - `cms_no_raw_key`
//! - `cms_unused_slot`
//! - `cms_deprecated_slot`
//! - `cms_missing_fallback`

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering;

use leptoskit_config::LintLevel;
use leptoskit_lint::Rule;
use leptoskit_lint::lint_paths;

static COUNTER: AtomicU64 = AtomicU64::new(0);

fn temp_project(toml: &str, files: &[(&str, &str)]) -> PathBuf {
	let id = COUNTER.fetch_add(1, Ordering::Relaxed);
	let root = std::env::temp_dir().join(format!("leptoskit-lint-cms-{}-{id}", std::process::id()));
	let _ = fs::remove_dir_all(&root);
	fs::create_dir_all(&root).expect("create temp project");
	fs::write(root.join("leptoskit.toml"), toml).expect("write leptoskit.toml");
	for (rel, contents) in files {
		let path = root.join(rel);
		if let Some(parent) = path.parent() {
			fs::create_dir_all(parent).expect("create parent");
		}
		fs::write(path, contents).expect("write source");
	}
	root
}

#[test]
fn clean_typed_enum_slots_produce_zero_cms_findings() {
	let root = temp_project(
		"[cms]\n",
		&[
			(
				"src/slots.rs",
				r#"
#[derive(Clone, Copy, Debug, cms::Slots)]
pub enum SiteSlots {
	#[cms(key = "home.hero")]
	HomeHero,
	#[cms(key = "about.office-photo", fallback = "/assets/office.webp")]
	AboutOfficePhoto,
	#[cms(key = "site.announcement")]
	SiteAnnouncement,
}
"#,
			),
			(
				"src/home.rs",
				r#"
#[component]
pub fn HomePage() -> Element {
	View()
		.child(
			cms::Slot::<HomeHero>(SiteSlots::HomeHero)
				.fallback(|| HomeHero::default())
				.render(|hero| Text(hero.title)),
		)
		.child(
			cms::ImageSlot(SiteSlots::AboutOfficePhoto)
				.accessibility_label("Office"),
		)
		.child(cms::Region(SiteSlots::SiteAnnouncement).empty_if_unpublished())
}
"#,
			),
		],
	);

	let report = lint_paths(std::slice::from_ref(&root)).expect("lint");
	let _ = fs::remove_dir_all(&root);

	let cms_findings: Vec<_> = report
		.diagnostics
		.iter()
		.filter(|d| d.finding.rule.is_cms())
		.collect();
	assert!(
		cms_findings.is_empty(),
		"expected zero CMS findings, got: {cms_findings:#?}"
	);
}

#[test]
fn raw_string_key_is_denied_under_strict_cms_config() {
	let root = temp_project(
		"[cms]\n",
		&[(
			"src/about.rs",
			r#"
#[component]
pub fn AboutPage() -> Element {
	cms::ImageSlot("about.office-photo")
		.fallback("/assets/office.webp")
		.accessibility_label("Office")
}
"#,
		)],
	);

	let report = lint_paths(std::slice::from_ref(&root)).expect("lint");
	let _ = fs::remove_dir_all(&root);

	let raw_key: Vec<_> = report
		.diagnostics
		.iter()
		.filter(|d| d.finding.rule == Rule::CmsNoRawKey)
		.collect();
	assert_eq!(raw_key.len(), 1, "{:#?}", report.diagnostics);
	assert_eq!(raw_key[0].level, LintLevel::Deny);
	assert!(raw_key[0].finding.message.contains("about.office-photo"));
	assert!(raw_key[0].finding.help.contains("AboutOfficePhoto"));
}

#[test]
fn cross_file_unused_and_deprecated_slots_are_detected_before_deploy() {
	let root = temp_project(
		"[cms]\n",
		&[
			(
				"src/slots.rs",
				r#"
#[derive(Clone, Copy, Debug, cms::Slots)]
pub enum MarketingSlots {
	#[cms(key = "home.hero")]
	HomeHero,
	#[cms(key = "home.removed-promo")]
	RemovedPromo,
	#[cms(key = "home.old-banner", deprecated = "Migrate to MarketingSlots::HomeHero")]
	OldBanner,
}
"#,
			),
			(
				"src/page.rs",
				r"
#[component]
pub fn Page() -> Element {
	View()
		.child(cms::Region(MarketingSlots::HomeHero).empty_if_unpublished())
		.child(cms::Region(MarketingSlots::OldBanner).empty_if_unpublished())
}
",
			),
		],
	);

	let report = lint_paths(std::slice::from_ref(&root)).expect("lint");
	let _ = fs::remove_dir_all(&root);

	let unused: Vec<_> = report
		.diagnostics
		.iter()
		.filter(|d| d.finding.rule == Rule::CmsUnusedSlot)
		.collect();
	assert_eq!(unused.len(), 1, "{:#?}", report.diagnostics);
	assert!(unused[0].finding.message.contains("RemovedPromo"));
	assert!(unused[0].finding.message.contains("home.removed-promo"));

	let deprecated: Vec<_> = report
		.diagnostics
		.iter()
		.filter(|d| d.finding.rule == Rule::CmsDeprecatedSlot)
		.collect();
	assert_eq!(deprecated.len(), 1, "{:#?}", report.diagnostics);
	assert!(deprecated[0].finding.message.contains("OldBanner"));
	assert!(
		deprecated[0]
			.finding
			.message
			.contains("Migrate to MarketingSlots::HomeHero")
	);
}

#[test]
fn missing_fallback_is_reported_unless_variant_or_chain_provides_one() {
	let root = temp_project(
		"[cms]\n",
		&[
			(
				"src/slots.rs",
				r#"
#[derive(Clone, Copy, Debug, cms::Slots)]
pub enum PageSlots {
	#[cms(key = "home.hero")]
	HomeHero,
	#[cms(key = "about.photo", fallback = "/assets/team.webp")]
	AboutPhoto,
}
"#,
			),
			(
				"src/view.rs",
				r#"
#[component]
pub fn Page() -> Element {
	View()
		.child(cms::Slot::<HomeHero>(PageSlots::HomeHero).render(|h| Text(h.title)))
		.child(cms::ImageSlot(PageSlots::AboutPhoto).accessibility_label("Team"))
		.child(cms::DocumentView::<PrivacyPolicy>::new().render(|doc| Text(doc.summary)))
}
"#,
			),
		],
	);

	let report = lint_paths(std::slice::from_ref(&root)).expect("lint");
	let _ = fs::remove_dir_all(&root);

	let missing: Vec<_> = report
		.diagnostics
		.iter()
		.filter(|d| d.finding.rule == Rule::CmsMissingFallback)
		.collect();
	assert_eq!(missing.len(), 2, "{:#?}", report.diagnostics);
	assert!(missing[0].finding.message.contains("cms::Slot"));
	assert!(missing[1].finding.message.contains("cms::DocumentView"));
}

#[test]
fn allow_comments_silence_cms_rules() {
	let root = temp_project(
		"[cms]\n",
		&[(
			"src/legacy.rs",
			r#"
#[derive(Clone, Copy, Debug, cms::Slots)]
pub enum LegacySlots {
	// leptoskit-lint: allow(cms_unused_slot)
	#[cms(key = "legacy.banner")]
	LegacyBanner,
}

#[component]
pub fn Legacy() -> Element {
	// leptoskit-lint: allow(cms_no_raw_key, cms_missing_fallback)
	cms::Region("legacy.inline")
}
"#,
		)],
	);

	let report = lint_paths(std::slice::from_ref(&root)).expect("lint");
	let _ = fs::remove_dir_all(&root);

	let cms_findings: Vec<_> = report
		.diagnostics
		.iter()
		.filter(|d| d.finding.rule.is_cms())
		.collect();
	assert!(
		cms_findings.is_empty(),
		"expected allow comments to silence findings, got: {cms_findings:#?}"
	);
}

#[test]
fn live_only_slots_accept_unavailable_and_flag_missing_handler() {
	let root = temp_project(
		"[cms]\n",
		&[
			(
				"src/slots.rs",
				r#"
#[derive(Clone, Copy, Debug, cms::Slots)]
pub enum PricingSlots {
	#[cms(key = "pricing.pro-monthly", freshness = "live-only")]
	ProMonthly,
	#[cms(key = "pricing.enterprise-rate", freshness = "no-stale")]
	EnterpriseRate,
}
"#,
			),
			(
				"src/pricing.rs",
				r#"
#[component]
pub fn PricingPage() -> Element {
	View()
		.child(
			cms::Slot::<Price>(PricingSlots::ProMonthly)
				.pending_after_ms(200, || SkeletonText(1))
				.unavailable(|| Text("Live price unavailable"))
				.render(|p| Text(p.formatted)),
		)
		.child(cms::Slot::<Price>(PricingSlots::EnterpriseRate).render(|p| Text(p.formatted)))
}
"#,
			),
		],
	);

	let report = lint_paths(std::slice::from_ref(&root)).expect("lint");
	let _ = fs::remove_dir_all(&root);

	let missing: Vec<_> = report
		.diagnostics
		.iter()
		.filter(|d| d.finding.rule == Rule::CmsMissingFallback)
		.collect();
	assert_eq!(missing.len(), 1, "{:#?}", report.diagnostics);
	assert!(missing[0].finding.message.contains("live-only"));
	assert!(missing[0].finding.help.contains("unavailable"));
}

#[test]
fn discover_cms_slots_reports_live_only_fallback_deprecated_and_reference_state() {
	let root = temp_project(
		"[cms]\n",
		&[
			(
				"src/slots.rs",
				r#"
#[derive(Clone, Copy, Debug, cms::Slots)]
pub enum SiteSlots {
	#[cms(key = "home.hero", fallback = "Hi")]
	Hero,
	#[cms(key = "pricing.live", freshness = "live-only")]
	LivePrice,
	#[cms(key = "old.banner", deprecated = "Use Hero")]
	OldBanner,
}
"#,
			),
			(
				"src/page.rs",
				r#"
#[component]
pub fn Home() -> Element {
	View()
		.child(cms::Slot(SiteSlots::Hero))
		.child(cms::Slot(SiteSlots::LivePrice).unavailable(|| Text("N/A")))
}
"#,
			),
		],
	);

	let slots = leptoskit_lint::discover_cms_slots(std::slice::from_ref(&root)).expect("discover");
	let _ = fs::remove_dir_all(&root);

	assert_eq!(slots.len(), 3);
	let hero = slots.iter().find(|s| s.variant_name == "Hero").unwrap();
	assert_eq!(hero.key.as_deref(), Some("home.hero"));
	assert!(hero.has_fallback);
	assert!(!hero.is_live_only);
	assert!(hero.referenced);

	let price = slots
		.iter()
		.find(|s| s.variant_name == "LivePrice")
		.unwrap();
	assert!(price.is_live_only);
	assert!(price.referenced);

	let old = slots
		.iter()
		.find(|s| s.variant_name == "OldBanner")
		.unwrap();
	assert_eq!(old.deprecated.as_deref(), Some("Use Hero"));
	assert!(!old.referenced);
}
