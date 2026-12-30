//! Comprehensive integration tests for `leptoskit_cms_templates`:
//! - All 5 official templates render valid builder trees resolving cleanly via `StyleContext`.
//! - `[cms.sites.<name>]` host (`subdomain`/`domain`), path (`mount`), and `301` redirect routing.
//! - Canonical SEO `<link rel="canonical">`, `hreflang`, `noindex` on `*.leptoskit.app`/preview,
//!   Atom 1.0, JSON Feed 1.1, RSS 2.0, `sitemap.xml`, `robots.txt`, `llms.txt`, and Canvist OG SVG/PNG.
//! - Ejected projects for all 5 templates parse via `LeptoskitConfig::from_toml` and pass
//!   `leptoskit_lint::lint_paths` with 0 diagnostics.

use std::collections::BTreeMap;
use std::path::Path;

use leptoskit_cms::MediaRef;
use leptoskit_cms::RedirectTable;
use leptoskit_cms::RichText;
use leptoskit_cms::SiteFeedItem;
use leptoskit_cms::render_llms_txt;
use leptoskit_cms::render_rss_xml;
use leptoskit_cms::render_sitemap_xml;
use leptoskit_cms_templates::BlogPost;
use leptoskit_cms_templates::CanonicalHead;
use leptoskit_cms_templates::ChangelogEntry;
use leptoskit_cms_templates::DocPage;
use leptoskit_cms_templates::LandingSection;
use leptoskit_cms_templates::PortfolioProject;
use leptoskit_cms_templates::RouteResolution;
use leptoskit_cms_templates::SiteRenderTarget;
use leptoskit_cms_templates::SiteRouter;
use leptoskit_cms_templates::SiteThemeTokens;
use leptoskit_cms_templates::TemplateKind;
use leptoskit_cms_templates::eject_template_project;
use leptoskit_cms_templates::render_atom_xml;
use leptoskit_cms_templates::render_blog_index;
use leptoskit_cms_templates::render_blog_post;
use leptoskit_cms_templates::render_changelog_feed;
use leptoskit_cms_templates::render_docs_page;
use leptoskit_cms_templates::render_json_feed;
use leptoskit_cms_templates::render_landing_page;
use leptoskit_cms_templates::render_portfolio_grid;
use leptoskit_cms_templates::render_post_og_png;
use leptoskit_cms_templates::render_post_og_svg;
use leptoskit_cms_templates::render_robots_txt;
use leptoskit_config::LeptoskitConfig;
use leptoskit_config::ThemeConfig;
use leptoskit_native::Element;
use leptoskit_native::StyleContext;

fn collect_text(el: &Element, out: &mut Vec<String>) {
	if let Some(txt) = el.props.text.as_deref() {
		out.push(txt.to_owned());
	}
	for child in &el.children {
		collect_text(child, out);
	}
}

#[test]
fn all_five_official_templates_render_with_theme_inheritance_and_valid_styles() {
	let theme_cfg = ThemeConfig {
		colors: BTreeMap::from([
			("background".to_owned(), "#111827".to_owned()),
			("primary".to_owned(), "#4f46e5".to_owned()),
		]),
		..ThemeConfig::default()
	};
	let theme = SiteThemeTokens::from_config("Acme Engineering", &theme_cfg);
	assert_eq!(theme.background, "#111827");
	assert_eq!(theme.accent, "#4f46e5");

	let post = BlogPost {
		slug: "instant-cms".to_owned(),
		title: "Instant CMS Launch".to_owned(),
		excerpt: "0.03 ms SWR TTFV on terrible networks.".to_owned(),
		author: "Alice".to_owned(),
		published_iso: "2026-12-30T00:00:00Z".to_owned(),
		tags: vec!["rust".to_owned(), "cms".to_owned()],
		cover: Some(MediaRef::new(
			"https://cdn.acme.com/cover.webp",
			"CMS Architecture",
		)),
		body: RichText::from_markdown("# Fast by default\n\nZero editor Wasm on public pages."),
	};
	assert!(post.reading_time_minutes() >= 1);

	let doc = DocPage {
		slug: "getting-started".to_owned(),
		section: "Guides".to_owned(),
		title: "Getting Started".to_owned(),
		summary: "Add [cms] in 30 seconds.".to_owned(),
		order: 1,
		body: RichText::from_markdown("Run `lk cms init`."),
	};
	let changelog = ChangelogEntry {
		slug: "v0-6".to_owned(),
		version: "v0.6.0".to_owned(),
		released_iso: "2026-12-30".to_owned(),
		headline: "LeptosKit CMS".to_owned(),
		highlights: vec![
			"Canvist CRDT rooms".to_owned(),
			"Subdomain blogs".to_owned(),
		],
		body: RichText::from_markdown("Zero-deploy content updates."),
	};
	let landing = LandingSection {
		id: "hero".to_owned(),
		heading: "Edit live without redeploys".to_owned(),
		subheading: "Built into LeptosKit and LeptosKit Cloud.".to_owned(),
		cta_label: Some("Launch Blog".to_owned()),
		cta_href: Some("/blog".to_owned()),
	};
	let project = PortfolioProject {
		slug: "lantern".to_owned(),
		title: "Lantern Engine".to_owned(),
		client: "LeptosKit".to_owned(),
		year: 2026,
		summary: "Cross-platform wgpu game host.".to_owned(),
		cover: Some(MediaRef::new("/assets/lantern.webp", "Lantern screenshot")),
		tags: vec!["wgpu".to_owned()],
	};

	let ctx = StyleContext::default();
	let trees = [
		render_blog_index(&theme, "/blog", std::slice::from_ref(&post)),
		render_blog_post(&theme, &post),
		render_docs_page(&theme, "/docs", std::slice::from_ref(&doc), &doc),
		render_changelog_feed(&theme, &[changelog]),
		render_landing_page(&theme, &[landing]),
		render_portfolio_grid(&theme, &[project]),
	];

	for tree in trees {
		let resolved = tree.resolved(&ctx);
		let mut texts = Vec::new();
		collect_text(&resolved, &mut texts);
		assert!(texts.join(" ").contains("Acme Engineering"));
	}

	// Verify pinned container image refs exist for every built-in template.
	for kind in TemplateKind::ALL {
		assert_eq!(TemplateKind::from_slug(kind.slug()), Some(kind));
		let release = kind.pinned_release();
		assert!(release.image.contains(kind.slug()));
	}
}

#[test]
fn site_router_handles_subdomains_custom_domains_mounts_and_301_redirects() {
	let toml = r#"
[app]
name = "acme"

[cms]
enabled = true

[cms.sites.blog]
subdomain = "blog"
template = "blog"

[cms.sites.docs]
domain = "docs.acme.io"
template = "docs"

[cms.sites.updates]
mount = "/changelog"
template = "changelog"
"#;
	let cfg = LeptoskitConfig::from_toml(toml, Path::new(".")).expect("valid leptoskit.toml");
	let cms = cfg.cms.as_ref().expect("[cms] present");
	let mut redirects = RedirectTable::default();
	redirects
		.add_redirect("/legacy-article", "/instant-cms")
		.unwrap();

	let router = SiteRouter::from_config(cms, Some("acme.com"), "acme.leptoskit.app", redirects);

	// 1. Subdomain blog.acme.com
	match router.resolve("blog.acme.com", "/instant-cms") {
		RouteResolution::Site(m) => {
			assert_eq!(m.site_name, "blog");
			assert_eq!(m.subpath, "/instant-cms");
			assert_eq!(m.canonical_origin, "https://blog.acme.com");
			assert!(!m.noindex_host);
			assert_eq!(
				m.target,
				SiteRenderTarget::BuiltInTemplate {
					template: TemplateKind::Blog
				}
			);
		}
		other => panic!("expected blog site match, got {other:?}"),
	}

	// 2. Explicit custom domain docs.acme.io
	match router.resolve("docs.acme.io", "/getting-started") {
		RouteResolution::Site(m) => {
			assert_eq!(m.site_name, "docs");
			assert_eq!(m.canonical_origin, "https://docs.acme.io");
		}
		other => panic!("expected docs site match, got {other:?}"),
	}

	// 3. Path-mounted /changelog on main domain
	match router.resolve("acme.com", "/changelog/v0-6") {
		RouteResolution::Site(m) => {
			assert_eq!(m.site_name, "updates");
			assert_eq!(m.subpath, "/v0-6");
		}
		other => panic!("expected mount site match, got {other:?}"),
	}

	// 4. 301 redirect fires before site dispatch
	assert_eq!(
		router.resolve("blog.acme.com", "/legacy-article"),
		RouteResolution::Redirect301 {
			location: "/instant-cms".to_owned()
		}
	);

	// 5. Fallback *.leptoskit.app subdomain flags noindex_host = true
	let fallback_router =
		SiteRouter::from_config(cms, None, "acme.leptoskit.app", RedirectTable::default());
	match fallback_router.resolve("blog.acme.leptoskit.app", "/") {
		RouteResolution::Site(m) => assert!(m.noindex_host),
		other => panic!("expected fallback match, got {other:?}"),
	}
}

#[test]
fn seo_canonical_hreflang_noindex_feeds_and_canvist_og_cards_work_end_to_end() {
	let locales = vec!["en".to_owned(), "fr".to_owned()];

	// Production custom domain is indexable with canonical + hreflang tags.
	let prod_head = CanonicalHead::build(leptoskit_cms_templates::CanonicalHeadInput {
		title: "Instant CMS",
		description: "Zero-deploy content",
		canonical_origin: "https://blog.acme.com",
		request_host: "blog.acme.com",
		path: "/instant-cms",
		locales: &locales,
		default_locale: "en",
		preview_mode: false,
		og_image_url: Some("https://blog.acme.com/og/instant-cms.png".to_owned()),
	});
	assert!(prod_head.robots_header.is_none());
	let tags = prod_head.to_html_tags();
	assert!(tags.contains("rel=\"canonical\" href=\"https://blog.acme.com/instant-cms\""));
	assert!(tags.contains("hreflang=\"fr\" href=\"https://blog.acme.com/fr/instant-cms\""));
	assert!(tags.contains("hreflang=\"x-default\""));
	assert!(tags.contains("og:image"));

	// Default *.leptoskit.app host emits noindex, nofollow to avoid duplicate indexing.
	let app_host_head = CanonicalHead::build(leptoskit_cms_templates::CanonicalHeadInput {
		title: "Instant CMS",
		description: "Zero-deploy content",
		canonical_origin: "https://blog.acme.com",
		request_host: "blog-acme.leptoskit.app",
		path: "/instant-cms",
		locales: &locales,
		default_locale: "en",
		preview_mode: false,
		og_image_url: None,
	});
	assert_eq!(
		app_host_head.robots_header.as_deref(),
		Some("noindex, nofollow")
	);
	assert!(render_robots_txt("https://blog.acme.com", true).contains("Disallow: /"));
	assert!(
		render_robots_txt("https://blog.acme.com", false)
			.contains("Sitemap: https://blog.acme.com/sitemap.xml")
	);

	// Syndication feeds: Atom 1.0, JSON Feed 1.1, RSS 2.0, Sitemap, llms.txt.
	let items = vec![SiteFeedItem {
		path: "/instant-cms".to_owned(),
		title: "Instant CMS Launch".to_owned(),
		summary: "Sub-millisecond SWR reads.".to_owned(),
		published_on: leptoskit_cms::Date::from_ymd(2026, 12, 30),
		locale: "en".to_owned(),
	}];
	let atom = render_atom_xml(
		"Acme Blog",
		"https://blog.acme.com",
		"2026-12-30T00:00:00Z",
		&items,
	);
	assert!(atom.contains("<feed xmlns=\"http://www.w3.org/2005/Atom\">"));
	assert!(atom.contains("https://blog.acme.com/instant-cms"));

	let jfeed = render_json_feed("Acme Blog", "https://blog.acme.com", &items);
	let parsed_json: serde_json::Value = serde_json::from_str(&jfeed).unwrap();
	assert_eq!(parsed_json["version"], "https://jsonfeed.org/version/1.1");

	let rss = render_rss_xml("Acme Blog", "https://blog.acme.com", "Blog", &items);
	assert!(rss.contains("<rss version=\"2.0\">"));
	let sitemap = render_sitemap_xml("https://blog.acme.com", &items);
	assert!(sitemap.contains("https://blog.acme.com/instant-cms"));
	let llms = render_llms_txt(
		"Acme Blog",
		"https://blog.acme.com",
		"Engineering blog",
		&items,
	);
	assert!(llms.contains("# Acme Blog"));

	// Canvist OpenGraph SVG + PNG rendering.
	let theme = SiteThemeTokens::default();
	let post = BlogPost {
		slug: "instant-cms".to_owned(),
		title: "CMS <Fast> & Safe".to_owned(),
		excerpt: "Zero-deploy content".to_owned(),
		author: "Alice".to_owned(),
		published_iso: "2026-12-30".to_owned(),
		tags: Vec::new(),
		cover: None,
		body: RichText::default(),
	};
	let svg = render_post_og_svg(&theme, "blog.acme.com", &post);
	assert!(svg.contains("CMS &lt;Fast&gt; &amp; Safe"));
	assert!(!svg.contains("<Fast>"));
	let png = render_post_og_png(&theme, 120, 63);
	assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));
}

#[test]
fn ejected_projects_for_all_templates_validate_config_and_pass_leptoskit_lint() {
	for kind in TemplateKind::ALL {
		let files = eject_template_project(
			kind,
			&format!("acme_{}", kind.slug()),
			Some(&format!("{}.acme.com", kind.slug())),
			Some("acme-shared"),
		);
		let toml = files.get("leptoskit.toml").expect("leptoskit.toml");
		let parsed = LeptoskitConfig::from_toml(toml, Path::new("."))
			.unwrap_or_else(|err| panic!("ejected {} config invalid: {err}", kind.slug()));
		assert!(parsed.cms.is_some());

		let tmp = tempfile::tempdir().unwrap();
		for (rel, contents) in &files {
			let dest = tmp.path().join(rel);
			if let Some(parent) = dest.parent() {
				std::fs::create_dir_all(parent).unwrap();
			}
			std::fs::write(&dest, contents).unwrap();
		}
		let src_dir = tmp.path().join("src");
		let report = leptoskit_lint::lint_paths(&[src_dir]).unwrap();
		assert!(
			report.diagnostics.is_empty(),
			"ejected {} src has lint diagnostics: {:#?}",
			kind.slug(),
			report.diagnostics
		);
	}

	// Also verify leptoskit_cms_templates' own source passes leptoskit_lint cleanly.
	let own_src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
	let own_report = leptoskit_lint::lint_paths(&[own_src]).unwrap();
	assert!(
		own_report.diagnostics.is_empty(),
		"leptoskit_cms_templates/src diagnostics: {:#?}",
		own_report.diagnostics
	);
}
