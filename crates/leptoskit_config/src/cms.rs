//! `[cms]`: database-backed dynamic content, Canvist collaborative editing,
//! attached blogs/sub-sites, media optimization, and agent-first CMS workflows.
//!
//! Declaring `[cms]` in `leptoskit.toml` configures how dynamic content is
//! stored, edited, cached, localized, and served across LeptosKit Cloud,
//! self-hosted LeptosKit Cloud, one-off `lk infra` deployments, and local
//! `lk dev`.
//!
//! ```toml
//! [cms]
//! mode = "auto"
//! locales = ["en", "fr"]
//! default_locale = "en"
//!
//! [cms.workflow]
//! require_review_for = ["privacy-policy", "terms-of-use"]
//! allow_agent_publish = false
//!
//! [cms.sites.blog]
//! subdomain = "blog"
//! template = "blog"
//! og_cards = true
//! rss = true
//! sitemap = true
//! llms_txt = true
//! ```

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::fmt;

use serde::Deserialize;
use serde::Serialize;

use crate::LeptoskitConfig;
use crate::cloud::Domain;
use crate::cloud::Slug;

/// Built-in official templates accepted by `[cms.sites.<name>].template`.
pub const BUILT_IN_SITE_TEMPLATES: &[&str] = &["blog", "docs", "changelog", "landing", "portfolio"];

/// Reserved URL prefixes that `[cms].studio_path` and `[cms.sites.<name>].mount`
/// cannot claim.
const RESERVED_PATH_PREFIXES: &[&str] = &["/pkg", "/api", "/live", "/_leptoskit/services"];

/// Maximum allowed media upload size cap in megabytes (`[cms.media].max_upload_mb`).
pub const MAX_UPLOAD_MB_LIMIT: u32 = 512;

/// Default Studio path on the app origin (`[cms].studio_path`).
pub const DEFAULT_STUDIO_PATH: &str = "/_leptoskit/cms";

/// Default media bucket slug (`[cms.media].bucket`).
pub const DEFAULT_MEDIA_BUCKET: &str = "cms-media";

/// Top-level `[cms]` configuration in `leptoskit.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields, default)]
pub struct CmsConfig {
	/// Enables CMS support for this application (default `true` when `[cms]` is
	/// present).
	#[serde(default = "default_true")]
	pub enabled: bool,
	/// Where the CMS runtime runs:
	/// - `"auto"` (default): managed Cloud CMS Hub on LeptosKit Cloud, embedded
	///   in-process in `lk dev` and standalone servers;
	/// - `"embedded"`: in-process inside the app server on the app's database;
	/// - `"service"`: dedicated `[services.cms]` sidecar process;
	/// - `"cloud"`: explicitly require a LeptosKit Cloud CMS Hub.
	pub mode: CmsMode,
	/// Whether to mount the lazy-loaded Canvist Studio on the app's own origin
	/// (default `true`). Set `false` in production if editors only use the
	/// LeptosKit Cloud Console.
	#[serde(default = "default_true")]
	pub studio_enabled: bool,
	/// Path prefix where the app-hosted Studio and preview endpoints mount
	/// (default `"/_leptoskit/cms"`).
	pub studio_path: String,
	/// Optional shared organization-level CMS space slug. When omitted, the
	/// project owns its own isolated space.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub space: Option<Slug>,
	/// Enabled content locales (BCP-47 lowercase tags such as `"en"`, `"fr"`,
	/// `"en-gb"`). Defaults to `["en"]`.
	#[serde(default = "default_locales")]
	pub locales: Vec<String>,
	/// Fallback locale used when a requested translation is missing (default
	/// `"en"`). Must appear in `locales`.
	#[serde(default = "default_locale")]
	pub default_locale: String,
	/// Enforces typed `#[derive(cms::Slots)]` enum keys instead of raw magic
	/// strings by raising `cms_no_raw_key` to an error in `lk lint` (default
	/// `true`).
	#[serde(default = "default_true")]
	pub strict_keys: bool,
	/// Editorial review gates and AI agent publishing rules (`[cms.workflow]`).
	#[serde(skip_serializing_if = "CmsWorkflowConfig::is_default")]
	pub workflow: CmsWorkflowConfig,
	/// Media uploads, responsive image formats, and privacy stripping
	/// (`[cms.media]`).
	#[serde(skip_serializing_if = "CmsMediaConfig::is_default")]
	pub media: CmsMediaConfig,
	/// Edge CDN caching and instant invalidation settings (`[cms.cache]`).
	#[serde(skip_serializing_if = "CmsCacheConfig::is_default")]
	pub cache: CmsCacheConfig,
	/// How non-production environments (`preview`, `staging`) bind to
	/// production CMS content (`[cms.environments]`).
	#[serde(skip_serializing_if = "CmsEnvironmentsConfig::is_default")]
	pub environments: CmsEnvironmentsConfig,
	/// Attached content sites served on subdomains, custom domains, or path
	/// prefixes (for example `[cms.sites.blog]`).
	#[serde(skip_serializing_if = "BTreeMap::is_empty")]
	pub sites: BTreeMap<String, CmsSiteConfig>,
}

impl Default for CmsConfig {
	fn default() -> Self {
		Self {
			enabled: true,
			mode: CmsMode::Auto,
			studio_enabled: true,
			studio_path: DEFAULT_STUDIO_PATH.to_owned(),
			space: None,
			locales: default_locales(),
			default_locale: default_locale(),
			strict_keys: true,
			workflow: CmsWorkflowConfig::default(),
			media: CmsMediaConfig::default(),
			cache: CmsCacheConfig::default(),
			environments: CmsEnvironmentsConfig::default(),
			sites: BTreeMap::new(),
		}
	}
}

/// Where the CMS engine, Canvist CRDT rooms, and media pipeline run.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "kebab-case")]
pub enum CmsMode {
	/// Managed Cloud CMS Hub on LeptosKit Cloud; embedded in-process in `lk dev`
	/// and single-node self-hosted servers.
	#[default]
	Auto,
	/// Embedded directly in the app's server binary using the app's database.
	Embedded,
	/// Separate `[services.cms]` sidecar process with its own database.
	Service,
	/// Explicitly requires a LeptosKit Cloud CMS Hub (`[cloud]` must be set).
	Cloud,
}

impl CmsMode {
	/// Lowercase identifier matching `leptoskit.toml`.
	#[must_use]
	pub const fn as_str(self) -> &'static str {
		match self {
			Self::Auto => "auto",
			Self::Embedded => "embedded",
			Self::Service => "service",
			Self::Cloud => "cloud",
		}
	}
}

impl fmt::Display for CmsMode {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.write_str(self.as_str())
	}
}

/// `[cms.workflow]`: review gates and agent publishing controls.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields, default)]
pub struct CmsWorkflowConfig {
	/// Collection or singleton slugs that require human review before
	/// publishing (for example `["privacy-policy", "terms-of-use"]`).
	#[serde(skip_serializing_if = "Vec::is_empty")]
	pub require_review_for: Vec<String>,
	/// Whether AI agents authenticating with scoped MCP/CLI tokens may publish
	/// directly to production without creating a reviewable draft first
	/// (default `false`).
	#[serde(skip_serializing_if = "std::ops::Not::not")]
	pub allow_agent_publish: bool,
}

impl CmsWorkflowConfig {
	fn is_default(&self) -> bool {
		*self == Self::default()
	}
}

/// Output image formats generated by the CMS media pipeline.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum CmsImageFormat {
	/// AVIF responsive variant.
	Avif,
	/// WebP responsive variant.
	Webp,
	/// PNG fallback variant.
	Png,
	/// JPEG fallback variant.
	Jpeg,
}

/// `[cms.media]`: media bucket, upload limits, responsive formats, and privacy.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields, default)]
pub struct CmsMediaConfig {
	/// Logical bucket slug used for CMS media assets (default `"cms-media"`).
	pub bucket: String,
	/// Maximum single upload size in megabytes (`1..=512`, default `25`).
	#[cfg_attr(feature = "schema", schemars(range(min = 1, max = 512)))]
	pub max_upload_mb: u32,
	/// Responsive image formats emitted for uploaded raster images (default
	/// `["avif", "webp"]`).
	pub formats: Vec<CmsImageFormat>,
	/// Strip EXIF metadata (such as GPS coordinates and camera serials) from
	/// uploaded images by default (`true`).
	#[serde(default = "default_true")]
	pub strip_exif: bool,
}

impl Default for CmsMediaConfig {
	fn default() -> Self {
		Self {
			bucket: DEFAULT_MEDIA_BUCKET.to_owned(),
			max_upload_mb: 25,
			formats: vec![CmsImageFormat::Avif, CmsImageFormat::Webp],
			strip_exif: true,
		}
	}
}

impl CmsMediaConfig {
	fn is_default(&self) -> bool {
		*self == Self::default()
	}
}

/// Default anti-flash delay in milliseconds before revealing loading chrome on
/// uncached or `live-only` CMS slots (`[cms.cache].loading_delay_ms`).
pub const DEFAULT_LOADING_DELAY_MS: u32 = 200;

/// Maximum allowed anti-flash loading delay in milliseconds
/// (`[cms.cache].loading_delay_ms`).
pub const MAX_LOADING_DELAY_MS: u32 = 5000;

/// Freshness policy controlling whether a CMS slot may render cached data
/// immediately while revalidating or must always require a live read.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "kebab-case")]
pub enum CmsFreshnessPolicy {
	/// Render cached/SSR content immediately (`0 ms`) and refresh silently in
	/// the background. Best for blogs, marketing sections, and editorial pages.
	#[default]
	StaleWhileRevalidate,
	/// Render cached content immediately while younger than
	/// `s_maxage_seconds + stale_while_revalidate_seconds`; once older, wait
	/// for a fresh read before displaying.
	MaxStale,
	/// Never display stale cached content (for example live prices, inventory,
	/// or real-time rates). Bypasses client persistent storage and edge stale
	/// caches; shows `.pending(...)` or `.unavailable(...)` when a live read
	/// cannot complete.
	#[serde(alias = "no-stale")]
	LiveOnly,
	/// Immutable content-addressed snapshot cached indefinitely until its
	/// revision hash changes.
	Immutable,
}

impl CmsFreshnessPolicy {
	/// Lowercase identifier matching `leptoskit.toml` and `#[cms(freshness = "...")]`.
	#[must_use]
	pub const fn as_str(self) -> &'static str {
		match self {
			Self::StaleWhileRevalidate => "stale-while-revalidate",
			Self::MaxStale => "max-stale",
			Self::LiveOnly => "live-only",
			Self::Immutable => "immutable",
		}
	}

	/// Returns `true` when this policy forbids serving stale cached data.
	#[must_use]
	pub const fn forbids_stale(self) -> bool {
		matches!(self, Self::LiveOnly)
	}
}

impl fmt::Display for CmsFreshnessPolicy {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.write_str(self.as_str())
	}
}

/// `[cms.cache]`: instant-first caching, freshness policies, anti-flash
/// loading delay, and tag-based edge invalidation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields, default)]
pub struct CmsCacheConfig {
	/// Default freshness policy applied to CMS slots unless overridden per slot
	/// via `#[cms(freshness = "...")]` or `live_only_slots` (default
	/// `"stale-while-revalidate"`).
	pub default_freshness: CmsFreshnessPolicy,
	/// Shared CDN cache lifetime (`s-maxage`) in seconds for published pages
	/// (default `3600`).
	pub s_maxage_seconds: u32,
	/// Stale-while-revalidate window in seconds after `s_maxage_seconds`
	/// expires (default `86400`).
	pub stale_while_revalidate_seconds: u32,
	/// Automatically purge matching edge cache tags (such as Cloudflare
	/// Cache-Tags) on every publish or rollback (default `true`).
	#[serde(default = "default_true")]
	pub edge_purge: bool,
	/// Persist non-`live-only` CMS snapshots locally on the client so repeat
	/// visits and terrible/offline connections render cached content instantly
	/// (default `true`). `live-only` slots are never persisted locally.
	#[serde(default = "default_true")]
	pub client_persist: bool,
	/// Anti-flash delay in milliseconds before revealing loading chrome or a
	/// skeleton on `live-only` or cold uncached slots (`0..=5000`, default
	/// `200`). Fast loads complete before the delay so users never see a
	/// skeleton flash.
	#[serde(default = "default_loading_delay_ms")]
	#[cfg_attr(feature = "schema", schemars(range(min = 0, max = 5000)))]
	pub loading_delay_ms: u32,
	/// Slot keys (such as `"pricing.pro-monthly"`) or wildcard prefixes ending
	/// in `".*"` (such as `"pricing.*"`) that must never be served from stale
	/// cache at the edge or on the client.
	#[serde(skip_serializing_if = "Vec::is_empty")]
	pub live_only_slots: Vec<String>,
}

impl Default for CmsCacheConfig {
	fn default() -> Self {
		Self {
			default_freshness: CmsFreshnessPolicy::StaleWhileRevalidate,
			s_maxage_seconds: 3600,
			stale_while_revalidate_seconds: 86_400,
			edge_purge: true,
			client_persist: true,
			loading_delay_ms: DEFAULT_LOADING_DELAY_MS,
			live_only_slots: Vec::new(),
		}
	}
}

impl CmsCacheConfig {
	fn is_default(&self) -> bool {
		*self == Self::default()
	}

	/// Returns `true` if `slot_key` is matched by `[cms.cache].live_only_slots`
	/// or if `default_freshness` is [`CmsFreshnessPolicy::LiveOnly`].
	#[must_use]
	pub fn is_live_only_slot(&self, slot_key: &str) -> bool {
		if self.default_freshness.forbids_stale() {
			return true;
		}
		self.live_only_slots.iter().any(|pattern| {
			if let Some(prefix) = pattern.strip_suffix(".*") {
				slot_key
					.strip_prefix(prefix)
					.is_some_and(|rest| rest.starts_with('.'))
			} else {
				slot_key == pattern
			}
		})
	}
}

/// How a non-production environment binds to production CMS data.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "kebab-case")]
pub enum CmsEnvironmentBinding {
	/// Read-only view of production's published snapshot with an ephemeral
	/// scratch overlay for preview writes.
	MirrorProduction,
	/// Isolated writable copy forked from production when the environment is
	/// created, promotable back via `lk cms promote`.
	ForkProduction,
	/// Empty, fully independent CMS space.
	Isolated,
}

/// `[cms.environments]`: non-production content binding policy.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields, default)]
pub struct CmsEnvironmentsConfig {
	/// Binding used by pull-request preview environments (default
	/// `"mirror-production"`).
	pub preview: CmsEnvironmentBinding,
	/// Binding used by staging environments (default `"fork-production"`).
	pub staging: CmsEnvironmentBinding,
}

impl Default for CmsEnvironmentsConfig {
	fn default() -> Self {
		Self {
			preview: CmsEnvironmentBinding::MirrorProduction,
			staging: CmsEnvironmentBinding::ForkProduction,
		}
	}
}

impl CmsEnvironmentsConfig {
	fn is_default(&self) -> bool {
		*self == Self::default()
	}
}

/// Theme inheritance mode for an attached `[cms.sites.<name>]` site.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "kebab-case")]
pub enum CmsSiteTheme {
	/// Inherit `[theme]` colors, lengths, and fonts from `leptoskit.toml`.
	#[default]
	Inherit,
	/// Use theme overrides stored inside the CMS space.
	Custom,
}

/// `[cms.sites.<name>]`: an attached blog, docs, changelog, or landing site
/// served from the same project and CMS space.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields, default)]
#[expect(
	clippy::struct_excessive_bools,
	reason = "independent site feature switches (og_cards, rss, sitemap, llms_txt)"
)]
pub struct CmsSiteConfig {
	/// Subdomain label attached under the environment's primary custom domain
	/// (for example `"blog"` → `blog.example.com`). Mutually exclusive with
	/// `domain` and `mount`.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub subdomain: Option<String>,
	/// Explicit custom hostname for this site (for example
	/// `"blog.example.com"`). Mutually exclusive with `subdomain` and `mount`.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub domain: Option<String>,
	/// Path prefix on the main application origin (for example `"/blog"`).
	/// Mutually exclusive with `subdomain` and `domain`.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub mount: Option<String>,
	/// Built-in template (`"blog"`, `"docs"`, `"changelog"`, `"landing"`,
	/// `"portfolio"`) or `https://` template repository URL. Mutually exclusive
	/// with `frontend`.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub template: Option<String>,
	/// Workspace frontend key declared under `[frontends]` that renders this
	/// site. Mutually exclusive with `template`.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub frontend: Option<String>,
	/// Collection slugs surfaced by this site (when empty, uses the template's
	/// default collections).
	#[serde(skip_serializing_if = "Vec::is_empty")]
	pub collections: Vec<String>,
	/// Whether this site inherits `[theme]` tokens from `leptoskit.toml`
	/// (`"inherit"`, default) or uses CMS-managed theme tokens (`"custom"`).
	pub theme: CmsSiteTheme,
	/// Auto-render `OpenGraph` (`og:image`) PNG cards server-side via Canvist
	/// `headless-scene` (default `true`).
	#[serde(default = "default_true")]
	pub og_cards: bool,
	/// Serve `/rss.xml`, `/atom.xml`, and `/feed.json` (default `true`).
	#[serde(default = "default_true")]
	pub rss: bool,
	/// Serve `/sitemap.xml` and `/robots.txt` using canonical URLs (default
	/// `true`).
	#[serde(default = "default_true")]
	pub sitemap: bool,
	/// Serve `/llms.txt` Markdown index of published content for AI agents
	/// (default `true`).
	#[serde(default = "default_true")]
	pub llms_txt: bool,
}

impl Default for CmsSiteConfig {
	fn default() -> Self {
		Self {
			subdomain: None,
			domain: None,
			mount: None,
			template: None,
			frontend: None,
			collections: Vec::new(),
			theme: CmsSiteTheme::Inherit,
			og_cards: true,
			rss: true,
			sitemap: true,
			llms_txt: true,
		}
	}
}

const fn default_true() -> bool {
	true
}

const fn default_loading_delay_ms() -> u32 {
	DEFAULT_LOADING_DELAY_MS
}

fn default_locales() -> Vec<String> {
	vec!["en".to_owned()]
}

fn default_locale() -> String {
	"en".to_owned()
}

fn is_valid_locale(tag: &str) -> bool {
	if tag.is_empty() || tag.len() > 35 {
		return false;
	}
	let mut segments = tag.split('-');
	let Some(primary) = segments.next() else {
		return false;
	};
	if !(2..=3).contains(&primary.len()) || !primary.bytes().all(|b| b.is_ascii_lowercase()) {
		return false;
	}
	segments.all(|segment| {
		(2..=8).contains(&segment.len())
			&& segment
				.bytes()
				.all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
	})
}

fn is_valid_dns_label(label: &str) -> bool {
	(1..=63).contains(&label.len())
		&& !label.starts_with('-')
		&& !label.ends_with('-')
		&& label
			.bytes()
			.all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

fn validate_path_prefix(field: &str, path: &str) -> Result<(), String> {
	if !path.starts_with('/') {
		return Err(format!("{field} `{path}` must start with `/`"));
	}
	if path == "/" {
		return Err(format!(
			"{field} cannot be `/`; choose a dedicated prefix such as `/blog` or `/_leptoskit/cms`"
		));
	}
	if path.ends_with('/') {
		return Err(format!("{field} `{path}` must not end with a trailing `/`"));
	}
	if path.contains("//")
		|| path.contains("..")
		|| path.bytes().any(|b| {
			b.is_ascii_whitespace() || b.is_ascii_control() || matches!(b, b'?' | b'#' | b'\\')
		}) {
		return Err(format!(
			"{field} `{path}` must be a clean URL path prefix with no whitespace, `..`, query, or fragment"
		));
	}
	for reserved in RESERVED_PATH_PREFIXES {
		if path == *reserved
			|| path
				.strip_prefix(reserved)
				.is_some_and(|rest| rest.starts_with('/'))
		{
			return Err(format!(
				"{field} `{path}` overlaps reserved leptoskit path `{reserved}`"
			));
		}
	}
	Ok(())
}

fn path_overlaps(left: &str, right: &str) -> bool {
	left == right
		|| left
			.strip_prefix(right)
			.is_some_and(|rest| rest.starts_with('/'))
		|| right
			.strip_prefix(left)
			.is_some_and(|rest| rest.starts_with('/'))
}

fn validate_slug_like(field: &str, value: &str) -> Result<(), String> {
	if value.is_empty()
		|| value.len() > 64
		|| value.starts_with('-')
		|| value.ends_with('-')
		|| value.contains("--")
		|| !value
			.bytes()
			.all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
	{
		return Err(format!(
			"{field} `{value}` must be lowercase letters, digits, and single hyphens (for example `privacy-policy`)"
		));
	}
	Ok(())
}

fn validate_slot_key_pattern(field: &str, pattern: &str) -> Result<(), String> {
	let core = pattern.strip_suffix(".*").unwrap_or(pattern);
	if core.is_empty()
		|| pattern.len() > 128
		|| core.starts_with('.')
		|| core.ends_with('.')
		|| core.contains("..")
		|| !core.bytes().all(|b| {
			b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'.' | b'-' | b'_')
		}) {
		return Err(format!(
			"{field} `{pattern}` must be a lowercase slot key (for example \
			 `pricing.pro-monthly`) or prefix wildcard (for example `pricing.*`)"
		));
	}
	Ok(())
}

impl CmsConfig {
	/// Validates `[cms]` against the enclosing [`LeptoskitConfig`], returning
	/// the first human-readable problem if invalid.
	#[must_use]
	pub fn problem(&self, root: &LeptoskitConfig) -> Option<String> {
		if !self.enabled {
			return None;
		}

		if self.mode == CmsMode::Cloud && root.cloud.is_none() {
			return Some(
				"cms.mode = \"cloud\" requires a [cloud] table in leptoskit.toml; add [cloud] or \
				 use mode = \"auto\""
					.to_owned(),
			);
		}

		if self.studio_enabled
			&& let Err(reason) = validate_path_prefix("cms.studio_path", &self.studio_path)
		{
			return Some(reason);
		}

		if self.locales.is_empty() {
			return Some(
				"cms.locales must contain at least one locale such as `\"en\"`".to_owned(),
			);
		}

		let mut seen_locales = BTreeSet::new();
		for locale in &self.locales {
			if !is_valid_locale(locale) {
				return Some(format!(
					"cms.locales contains invalid locale `{locale}`; use lowercase BCP-47 tags \
					 such as `en`, `fr`, or `en-gb`"
				));
			}
			if !seen_locales.insert(locale.as_str()) {
				return Some(format!("cms.locales lists `{locale}` more than once"));
			}
		}

		if !seen_locales.contains(self.default_locale.as_str()) {
			return Some(format!(
				"cms.default_locale `{}` must be listed in cms.locales",
				self.default_locale
			));
		}

		for slug in &self.workflow.require_review_for {
			if let Err(reason) = validate_slug_like("cms.workflow.require_review_for", slug) {
				return Some(reason);
			}
		}

		if let Err(reason) = Slug::parse(&self.media.bucket) {
			return Some(format!(
				"cms.media.bucket `{}` is not a valid bucket slug: {reason}",
				self.media.bucket
			));
		}

		if !(1..=MAX_UPLOAD_MB_LIMIT).contains(&self.media.max_upload_mb) {
			return Some(format!(
				"cms.media.max_upload_mb must be between 1 and {MAX_UPLOAD_MB_LIMIT}"
			));
		}

		if self.media.formats.is_empty() {
			return Some(
				"cms.media.formats must list at least one format (such as `[\"avif\", \"webp\"]`)"
					.to_owned(),
			);
		}

		if self.cache.loading_delay_ms > MAX_LOADING_DELAY_MS {
			return Some(format!(
				"cms.cache.loading_delay_ms must be between 0 and {MAX_LOADING_DELAY_MS}"
			));
		}

		for pattern in &self.cache.live_only_slots {
			if let Err(reason) = validate_slot_key_pattern("cms.cache.live_only_slots", pattern) {
				return Some(reason);
			}
		}

		if let Some(problem) = self.validate_sites(root) {
			return Some(problem);
		}

		None
	}

	fn validate_sites(&self, root: &LeptoskitConfig) -> Option<String> {
		let mut seen_subdomains = BTreeSet::new();
		let mut seen_domains = BTreeSet::new();
		let mut seen_mounts: Vec<(String, String)> = Vec::new();

		for (name, site) in &self.sites {
			if let Err(reason) = Slug::parse(name) {
				return Some(format!(
					"cms.sites.{name}: site name must be a valid slug: {reason}"
				));
			}

			let placement_count = usize::from(site.subdomain.is_some())
				+ usize::from(site.domain.is_some())
				+ usize::from(site.mount.is_some());
			if placement_count != 1 {
				return Some(format!(
					"cms.sites.{name} must set exactly one of `subdomain`, `domain`, or `mount`"
				));
			}

			if let Some(subdomain) = &site.subdomain {
				if !is_valid_dns_label(subdomain) {
					return Some(format!(
						"cms.sites.{name}.subdomain `{subdomain}` must be a lowercase DNS label \
						 such as `blog`"
					));
				}
				if !seen_subdomains.insert(subdomain.as_str()) {
					return Some(format!(
						"cms.sites.{name}.subdomain `{subdomain}` is already claimed by another \
						 CMS site"
					));
				}
			}

			if let Some(domain) = &site.domain {
				if let Err(error) = Domain::parse(domain) {
					return Some(format!("cms.sites.{name}.domain: {error}"));
				}
				if !seen_domains.insert(domain.as_str()) {
					return Some(format!(
						"cms.sites.{name}.domain `{domain}` is already claimed by another CMS site"
					));
				}
			}

			if let Some(mount) = &site.mount {
				if let Err(reason) = validate_path_prefix(&format!("cms.sites.{name}.mount"), mount)
				{
					return Some(reason);
				}
				if self.studio_enabled && path_overlaps(mount, &self.studio_path) {
					return Some(format!(
						"cms.sites.{name}.mount `{mount}` overlaps cms.studio_path `{}`",
						self.studio_path
					));
				}
				for (other_name, other_mount) in &seen_mounts {
					if path_overlaps(mount, other_mount) {
						return Some(format!(
							"cms.sites.{name}.mount `{mount}` overlaps cms.sites.{other_name}.mount `{other_mount}`"
						));
					}
				}
				seen_mounts.push((name.clone(), mount.clone()));
			}

			if site.template.is_some() && site.frontend.is_some() {
				return Some(format!(
					"cms.sites.{name} cannot set both `template` and `frontend`"
				));
			}

			if let Some(template) = &site.template {
				let is_builtin = BUILT_IN_SITE_TEMPLATES.contains(&template.as_str());
				let is_https = template.starts_with("https://")
					&& template.len() > "https://".len()
					&& !template.chars().any(char::is_whitespace);
				if !is_builtin && !is_https {
					return Some(format!(
						"cms.sites.{name}.template `{template}` must be a built-in template ({}) \
						 or an `https://` repository URL",
						BUILT_IN_SITE_TEMPLATES.join(", ")
					));
				}
			} else if let Some(frontend) = &site.frontend {
				if !root.frontends.contains_key(frontend) {
					return Some(format!(
						"cms.sites.{name}.frontend `{frontend}` is not declared under [frontends]"
					));
				}
			} else if !BUILT_IN_SITE_TEMPLATES.contains(&name.as_str()) {
				return Some(format!(
					"cms.sites.{name} must set `template` (one of: {}) or `frontend`",
					BUILT_IN_SITE_TEMPLATES.join(", ")
				));
			}

			for collection in &site.collections {
				if let Err(reason) =
					validate_slug_like(&format!("cms.sites.{name}.collections"), collection)
				{
					return Some(reason);
				}
			}
		}

		None
	}
}
