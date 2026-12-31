//! Canonical SEO head tags (`canonical`, `hreflang`, `noindex` on preview/default
//! `*.leptoskit.app` hosts), Atom 1.0 + JSON Feed 1.1 + `robots.txt` generators,
//! and server-side Canvist `OpenGraph` social card (`SVG` + `RGBA PNG`) rendering.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use leptoskit_canvist::CanvasArtboard;
use leptoskit_cms::SiteFeedItem;
use serde::Deserialize;
use serde::Serialize;

use crate::catalog::BlogPost;
use crate::catalog::SiteThemeTokens;

/// Resolved SEO metadata for one rendered CMS page.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CanonicalHead {
	pub title: String,
	pub description: String,
	pub canonical_url: String,
	pub og_image_url: Option<String>,
	pub hreflang_alternates: Vec<(String, String)>,
	pub robots_header: Option<String>,
}

/// Input parameters for constructing [`CanonicalHead`].
pub struct CanonicalHeadInput<'a> {
	pub title: &'a str,
	pub description: &'a str,
	pub canonical_origin: &'a str,
	pub request_host: &'a str,
	pub path: &'a str,
	pub locales: &'a [String],
	pub default_locale: &'a str,
	pub preview_mode: bool,
	pub og_image_url: Option<String>,
}

impl CanonicalHead {
	/// Builds canonical metadata for `input.path` across `input.locales`,
	/// automatically emitting `X-Robots-Tag: noindex, nofollow` when served
	/// from a default `*.leptoskit.app` host or preview session so search
	/// engines index only the canonical custom domain.
	#[must_use]
	pub fn build(input: CanonicalHeadInput<'_>) -> Self {
		let origin = input.canonical_origin.trim_end_matches('/');
		let clean_path = if input.path.starts_with('/') {
			input.path.to_owned()
		} else {
			format!("/{}", input.path)
		};
		let canonical_url = format!("{origin}{clean_path}");

		let mut hreflang_alternates = Vec::new();
		for locale in input.locales {
			let localized = if locale == input.default_locale {
				canonical_url.clone()
			} else {
				format!("{origin}/{locale}{clean_path}")
			};
			hreflang_alternates.push((locale.clone(), localized));
		}
		if !input.locales.is_empty() {
			hreflang_alternates.push(("x-default".to_owned(), canonical_url.clone()));
		}

		let host_lower = input.request_host.trim().to_ascii_lowercase();
		let is_ephemeral_host = input.preview_mode
			|| host_lower.ends_with(".leptoskit.app")
			|| host_lower == "localhost"
			|| host_lower.starts_with("localhost:");
		let robots_header = is_ephemeral_host.then(|| "noindex, nofollow".to_owned());

		Self {
			title: input.title.to_owned(),
			description: input.description.to_owned(),
			canonical_url,
			og_image_url: input.og_image_url,
			hreflang_alternates,
			robots_header,
		}
	}

	/// Serializes `<link rel="canonical">`, `hreflang`, and `OpenGraph` `<meta>`
	/// tags with XML attribute escaping.
	#[must_use]
	pub fn to_html_tags(&self) -> String {
		let mut html = String::new();
		let _ = writeln!(
			html,
			"<link rel=\"canonical\" href=\"{}\">",
			escape_xml(&self.canonical_url)
		);
		let _ = writeln!(
			html,
			"<meta property=\"og:title\" content=\"{}\">",
			escape_xml(&self.title)
		);
		let _ = writeln!(
			html,
			"<meta property=\"og:description\" content=\"{}\">",
			escape_xml(&self.description)
		);
		if let Some(og) = &self.og_image_url {
			let _ = writeln!(
				html,
				"<meta property=\"og:image\" content=\"{}\">",
				escape_xml(og)
			);
		}
		for (lang, href) in &self.hreflang_alternates {
			let _ = writeln!(
				html,
				"<link rel=\"alternate\" hreflang=\"{}\" href=\"{}\">",
				escape_xml(lang),
				escape_xml(href)
			);
		}
		if let Some(robots) = &self.robots_header {
			let _ = writeln!(
				html,
				"<meta name=\"robots\" content=\"{}\">",
				escape_xml(robots)
			);
		}
		html
	}
}

/// Renders an Atom 1.0 XML feed for `items` using `canonical_origin`.
#[must_use]
pub fn render_atom_xml(
	site_title: &str,
	canonical_origin: &str,
	updated_iso: &str,
	items: &[SiteFeedItem],
) -> String {
	let origin = canonical_origin.trim_end_matches('/');
	let mut xml = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
	xml.push_str("<feed xmlns=\"http://www.w3.org/2005/Atom\">\n");
	let _ = writeln!(xml, "  <title>{}</title>", escape_xml(site_title));
	let _ = writeln!(xml, "  <id>{origin}/atom.xml</id>");
	let _ = writeln!(
		xml,
		"  <link href=\"{origin}/atom.xml\" rel=\"self\" type=\"application/atom+xml\"/>"
	);
	let _ = writeln!(xml, "  <link href=\"{origin}/\"/>");
	let _ = writeln!(xml, "  <updated>{}</updated>", escape_xml(updated_iso));

	for item in items {
		let url = format!("{origin}/{}", item.path.trim_start_matches('/'));
		let published = format!("{}T00:00:00Z", item.published_on);
		xml.push_str("  <entry>\n");
		let _ = writeln!(xml, "    <title>{}</title>", escape_xml(&item.title));
		let _ = writeln!(xml, "    <id>{}</id>", escape_xml(&url));
		let _ = writeln!(xml, "    <link href=\"{}\"/>", escape_xml(&url));
		let _ = writeln!(xml, "    <updated>{published}</updated>");
		let _ = writeln!(xml, "    <summary>{}</summary>", escape_xml(&item.summary));
		xml.push_str("  </entry>\n");
	}
	xml.push_str("</feed>\n");
	xml
}

/// Renders a JSON Feed 1.1 document (`application/feed+json`).
#[must_use]
pub fn render_json_feed(
	site_title: &str,
	canonical_origin: &str,
	items: &[SiteFeedItem],
) -> String {
	let origin = canonical_origin.trim_end_matches('/');
	let feed_items: Vec<serde_json::Value> = items
		.iter()
		.map(|item| {
			let url = format!("{origin}/{}", item.path.trim_start_matches('/'));
			let published = format!("{}T00:00:00Z", item.published_on);
			serde_json::json!({
				"id": url,
				"url": url,
				"title": item.title,
				"summary": item.summary,
				"date_published": published,
				"language": item.locale,
			})
		})
		.collect();

	serde_json::json!({
		"version": "https://jsonfeed.org/version/1.1",
		"title": site_title,
		"home_page_url": format!("{origin}/"),
		"feed_url": format!("{origin}/feed.json"),
		"items": feed_items,
	})
	.to_string()
}

/// Renders `/robots.txt` pointing to the canonical sitemap, or disallowing
/// indexing entirely on ephemeral `*.leptoskit.app` hosts.
#[must_use]
pub fn render_robots_txt(canonical_origin: &str, noindex_host: bool) -> String {
	if noindex_host {
		return "User-agent: *\nDisallow: /\n".to_owned();
	}
	let origin = canonical_origin.trim_end_matches('/');
	format!("User-agent: *\nAllow: /\nSitemap: {origin}/sitemap.xml\n")
}

/// Renders a deterministic, XML-escaped Canvist `OpenGraph` SVG card for `post`.
#[must_use]
pub fn render_post_og_svg(theme: &SiteThemeTokens, site_domain: &str, post: &BlogPost) -> String {
	let board =
		CanvasArtboard::og_card_template(&theme.site_name, &theme.background, &theme.accent);
	let bindings = BTreeMap::from([
		("post.title".to_owned(), post.title.clone()),
		("post.excerpt".to_owned(), post.excerpt.clone()),
		("post.author".to_owned(), post.author.clone()),
		("site.domain".to_owned(), site_domain.to_owned()),
	]);
	board.render_svg(&bindings)
}

/// Renders a valid RGBA PNG `OpenGraph` social card (`og:image`) server-side
/// via Canvist `CanvasArtboard::render_og_png`.
#[must_use]
pub fn render_post_og_png(theme: &SiteThemeTokens, max_width: u32, max_height: u32) -> Vec<u8> {
	let board =
		CanvasArtboard::og_card_template(&theme.site_name, &theme.background, &theme.accent);
	board.render_og_png(max_width, max_height)
}

fn escape_xml(raw: &str) -> String {
	let mut out = String::with_capacity(raw.len());
	for ch in raw.chars() {
		match ch {
			'&' => out.push_str("&amp;"),
			'<' => out.push_str("&lt;"),
			'>' => out.push_str("&gt;"),
			'"' => out.push_str("&quot;"),
			'\'' => out.push_str("&#39;"),
			_ => out.push(ch),
		}
	}
	out
}
