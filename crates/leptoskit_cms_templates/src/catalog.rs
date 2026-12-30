//! Official template catalog, pinned container image references, `[theme]`
//! inheritance, and typed models for `blog`, `docs`, `changelog`, `landing`,
//! and `portfolio`.

use leptoskit_cms::MediaRef;
use leptoskit_cms::RichText;
use leptoskit_config::ThemeConfig;
use serde::Deserialize;
use serde::Serialize;

/// Official built-in CMS site template.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TemplateKind {
	Blog,
	Docs,
	Changelog,
	Landing,
	Portfolio,
}

impl TemplateKind {
	/// Every built-in template in canonical catalog order.
	pub const ALL: [Self; 5] = [
		Self::Blog,
		Self::Docs,
		Self::Changelog,
		Self::Landing,
		Self::Portfolio,
	];

	/// Parses a built-in template slug (`"blog"`, `"docs"`, `"changelog"`,
	/// `"landing"`, `"portfolio"`).
	#[must_use]
	pub fn from_slug(slug: &str) -> Option<Self> {
		match slug.trim().to_ascii_lowercase().as_str() {
			"blog" => Some(Self::Blog),
			"docs" => Some(Self::Docs),
			"changelog" => Some(Self::Changelog),
			"landing" => Some(Self::Landing),
			"portfolio" => Some(Self::Portfolio),
			_ => None,
		}
	}

	/// Stable lowercase slug matching `[cms.sites.<name>].template` and
	/// `Source::Template { name }`.
	#[must_use]
	pub const fn slug(self) -> &'static str {
		match self {
			Self::Blog => "blog",
			Self::Docs => "docs",
			Self::Changelog => "changelog",
			Self::Landing => "landing",
			Self::Portfolio => "portfolio",
		}
	}

	/// Human-readable template name shown in CLI and Cloud Console.
	#[must_use]
	pub const fn title(self) -> &'static str {
		match self {
			Self::Blog => "LeptosKit Blog",
			Self::Docs => "LeptosKit Docs",
			Self::Changelog => "LeptosKit Changelog",
			Self::Landing => "LeptosKit Landing",
			Self::Portfolio => "LeptosKit Portfolio",
		}
	}

	/// Default CMS collection slugs provisioned for this template.
	#[must_use]
	pub const fn default_collections(self) -> &'static [&'static str] {
		match self {
			Self::Blog => &["posts", "authors", "tags"],
			Self::Docs => &["docs", "guides"],
			Self::Changelog => &["releases"],
			Self::Landing => &["pages", "testimonials"],
			Self::Portfolio => &["projects", "case-studies"],
		}
	}

	/// Returns the pinned official pre-built template container reference used
	/// by zero-compile `lk cloud launch --template <slug>` deployments.
	#[must_use]
	pub fn pinned_release(self) -> TemplateReleaseRef {
		TemplateReleaseRef {
			template: self,
			version: env!("CARGO_PKG_VERSION").to_owned(),
			image: format!(
				"ghcr.io/leptoskit/cms-template-{}:v{}",
				self.slug(),
				env!("CARGO_PKG_VERSION")
			),
		}
	}
}

/// Pinned official container reference for instant zero-compile template launches.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TemplateReleaseRef {
	pub template: TemplateKind,
	pub version: String,
	pub image: String,
}

/// Resolved visual design tokens inherited from `[theme]` in `leptoskit.toml`
/// (or overridden in the CMS space when `theme = "custom"`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SiteThemeTokens {
	pub site_name: String,
	pub background: String,
	pub accent: String,
	pub surface: String,
	pub foreground: String,
	pub font_display: String,
}

impl Default for SiteThemeTokens {
	fn default() -> Self {
		Self {
			site_name: "LeptosKit Site".to_owned(),
			background: "#0f172a".to_owned(),
			accent: "#2563eb".to_owned(),
			surface: "#ffffff".to_owned(),
			foreground: "#0f172a".to_owned(),
			font_display: "system-ui".to_owned(),
		}
	}
}

impl SiteThemeTokens {
	/// Inherits brand colors and typeface hints from `[theme]` in `leptoskit.toml`.
	#[must_use]
	pub fn from_config(site_name: impl Into<String>, theme: &ThemeConfig) -> Self {
		let mut out = Self {
			site_name: site_name.into(),
			..Self::default()
		};
		if let Some(bg) = theme
			.colors
			.get("background")
			.or_else(|| theme.colors.get("--background"))
		{
			out.background.clone_from(bg);
		}
		if let Some(accent) = theme
			.colors
			.get("primary")
			.or_else(|| theme.colors.get("accent"))
			.or_else(|| theme.colors.get("--primary"))
		{
			out.accent.clone_from(accent);
		}
		if let Some(surface) = theme
			.colors
			.get("surface")
			.or_else(|| theme.colors.get("--surface"))
		{
			out.surface.clone_from(surface);
		}
		if let Some(fg) = theme
			.colors
			.get("foreground")
			.or_else(|| theme.colors.get("--foreground"))
		{
			out.foreground.clone_from(fg);
		}
		if let Some(font_name) = theme.fonts.keys().next() {
			out.font_display.clone_from(font_name);
		}
		out
	}
}

/// Author profile record inside a `blog` site.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthorProfile {
	pub slug: String,
	pub name: String,
	pub role: String,
	pub avatar: Option<MediaRef>,
}

/// Article entry inside a `blog` site.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlogPost {
	pub slug: String,
	pub title: String,
	pub excerpt: String,
	pub author: String,
	pub published_iso: String,
	#[serde(default)]
	pub tags: Vec<String>,
	pub cover: Option<MediaRef>,
	pub body: RichText,
}

impl BlogPost {
	/// Estimates reading time in minutes (minimum 1 minute, 220 words/min).
	#[must_use]
	pub fn reading_time_minutes(&self) -> usize {
		let words = self.body.to_plain_text().split_whitespace().count();
		(words / 220).max(1)
	}
}

/// Documentation page inside a `docs` site.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocPage {
	pub slug: String,
	pub section: String,
	pub title: String,
	pub summary: String,
	pub order: u32,
	pub body: RichText,
}

/// Chronological product update inside a `changelog` site.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangelogEntry {
	pub slug: String,
	pub version: String,
	pub released_iso: String,
	pub headline: String,
	pub highlights: Vec<String>,
	pub body: RichText,
}

/// Structured section inside a `landing` site.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LandingSection {
	pub id: String,
	pub heading: String,
	pub subheading: String,
	pub cta_label: Option<String>,
	pub cta_href: Option<String>,
}

/// Case study / project card inside a `portfolio` site.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PortfolioProject {
	pub slug: String,
	pub title: String,
	pub client: String,
	pub year: u16,
	pub summary: String,
	pub cover: Option<MediaRef>,
	pub tags: Vec<String>,
}
