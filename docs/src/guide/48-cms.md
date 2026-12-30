# Dynamic content and CMS

> **Current status:** `[cms]` configuration validation, the JSON schema, all four CMS static lint rules in `leptoskit lint`, the `leptoskit_cms` / `leptoskit_cms_macros` runtime crates (instant SWR + LKW v1/LZ4 snapshot caching, strict `live-only` zero-stale enforcement, Canvist-compatible `RichTextView`, `DelayedLoading` / `LoadingState`), the `cms` fast-lane benchmark suite, and local `lk cms` CLI + `cms_*` developer MCP tools are live in the workspace today (`leptoskit_cms` and `leptoskit_cms_macros` remain `publish = false` pending crates.io placeholder registration). Lazy Canvist Studio Wasm UI and the hosted LeptosKit Cloud CMS Hub are rolling out in subsequent releases.

Hardcoding legal pages, marketing copy, hero images, or blog posts in Rust source forces a full code build and deployment every time a teammate fixes a typo or updates a privacy policy. LeptosKit CMS replaces static regions with database-backed content edited collaboratively through **Canvist** (rich text, inline Ink drawings, and visual Canvist Canvas scenes) or by AI agents over **CLI and MCP**, while keeping compile-time Rust safety and zero editor Wasm on public pages.

## Three ways to use LeptosKit CMS

### 1. Dynamic sections and legal pages on an existing app

Add `[cms]` to `leptoskit.toml` so editors and AI agents can update Privacy Policy, Terms of Use, About Us copy, banners, and images without redeploying code:

```toml
[cms]
mode = "auto" # Cloud CMS Hub on LeptosKit Cloud; embedded in lk dev / self-hosted
locales = ["en"]
default_locale = "en"
strict_keys = true # enforces typed enum keys in `lk lint`

[cms.workflow]
require_review_for = ["privacy-policy", "terms-of-use"]
allow_agent_publish = false # AI agents create reviewable drafts by default
```

### 2. An existing app plus a blog (subdomain or path)

Attach a blog (or docs, changelog, landing, or portfolio site) directly inside the same `leptoskit.toml` under `[cms.sites.<name>]`. Choose **exactly one** placement per site: `subdomain`, `domain`, or `mount`.

```toml
[cloud]
project = "acme-site"

[cloud.environments.production]
domains = ["acme.com"]

[cms]
mode = "auto"

[cms.sites.blog]
subdomain = "blog" # serves blog.acme.com (or use `mount = "/blog"` on the main origin)
template = "blog" # built-in template ("blog" | "docs" | "changelog" | "landing" | "portfolio") or `frontend = "<name>"`
collections = ["posts", "authors"]
theme = "inherit" # inherits `[theme]` colors, lengths, and fonts from leptoskit.toml
og_cards = true # auto-renders OpenGraph PNGs via Canvist headless-scene
rss = true
sitemap = true
llms_txt = true
```

### 3. A standalone blog or multi-locale content site

Host a dedicated blog on LeptosKit Cloud, a self-hosted LeptosKit Cloud, or your own Linux server (`lk infra`) with localized fallback chains and automatic responsive image variants:

```toml
[cms]
mode = "auto"
locales = ["en", "fr"]
default_locale = "en"

[cms.media]
bucket = "blog-media"
max_upload_mb = 25
formats = ["avif", "webp"]
strip_exif = true

[cms.cache]
s_maxage_seconds = 3600
stale_while_revalidate_seconds = 86400
edge_purge = true

[cms.sites.blog]
domain = "blog.example.com"
template = "blog"
```

## Type-safe slot enums (zero magic strings)

Magic string keys like `cms::ImageSlot("about.office-photo")` silently drift when pages are refactored, leaving dead entries in the database or typos that only fail after deployment. LeptosKit CMS uses **typed Rust enums** deriving `cms::Slots`:

```rust,ignore
use leptoskit::prelude::*;
use leptoskit_cms as cms;

#[derive(Clone, Copy, Debug, PartialEq, Eq, cms::Slots)]
pub enum SiteSlots {
	#[cms(key = "home.hero")]
	HomeHero,
	#[cms(key = "about.office-photo", fallback = "/assets/office.webp")]
	AboutOfficePhoto,
	#[cms(key = "site.announcement")]
	SiteAnnouncement,
	#[cms(key = "home.old-banner", deprecated = "Migrate to SiteSlots::SiteAnnouncement")]
	HomeOldBanner,
}
```

Pass enum variants directly to CMS components using LeptosKit builder syntax, and always provide a fallback (either on the component chain or via `#[cms(fallback = "...")]` on the enum variant):

```rust,ignore
#[derive(Clone, Debug, cms::Document)]
#[cms(singleton, slug = "privacy-policy", title = "Privacy Policy")]
pub struct PrivacyPolicy {
	pub effective_date: cms::Date,
	pub summary: String,
	pub body: cms::RichText,
}

#[derive(Clone, Debug, cms::Collection)]
#[cms(slug = "posts", title = "Blog Posts", route = "/posts/{slug}", localized)]
pub struct BlogPost {
	pub title: String,
	pub slug: cms::Slug,
	pub cover: Option<cms::MediaRef>,
	pub body: cms::RichText,
}

#[component]
pub fn AboutPage() -> Element {
	View()
		.class("mx-auto max-w-3xl gap-6 px-6 py-12")
		.child(cms::Region(SiteSlots::SiteAnnouncement).empty_if_unpublished())
		.child(
			cms::ImageSlot(SiteSlots::AboutOfficePhoto)
				.accessibility_label("Our studio workspace")
				.class("w-full rounded-2xl"),
		)
		.child(
			cms::DocumentView::<PrivacyPolicy>::new()
				.fallback(|| default_privacy_policy())
				.render(|doc| {
					View()
						.class("gap-4")
						.child(Heading(1, "Privacy Policy").class("text-3xl font-bold"))
						.child(Text(doc.summary).class("text-base text-slate-600"))
						.child(cms::RichTextView(&doc.body))
				}),
		)
}
```

## Instant-first caching, live-only data, and loading states

Waiting on a network round-trip before rendering page copy makes a site feel sluggish—especially on mobile or poor connections. LeptosKit CMS defaults to **instant-first rendering**:

- **Default (`stale-while-revalidate` + `client_persist = true`):** published blog posts, legal pages, and marketing sections render **immediately** from SSR HTML or the persisted local snapshot cache, even on terrible internet or offline, and update silently in the background when a newer revision arrives.
- **Never-stale data (`freshness = "live-only"`):** some values—like **live prices, inventory counts, or exchange rates**—must **never** show stale cached data because users can make decisions on outdated numbers. Mark those slots `freshness = "live-only"` (or list them in `[cms.cache].live_only_slots`) so they bypass client persistence and edge stale caches completely, and handle loading/failure with `.pending_after_ms(...)` and `.unavailable(...)`.
- **No skeleton flash on fast loads:** LeptosKit provides `Skeleton(width, height)`, `SkeletonCircle(diameter)`, `SkeletonText(lines)`, `ActivityIndicator`, `LoadingState(label)`, and zero-JS anti-flash `DelayedLoading(delay_ms, child)`, keeping skeleton loaders as a delayed last resort rather than the default. With `stale-while-revalidate` most slots render real content immediately with zero loading state; for `live-only` slots, `[cms.cache].loading_delay_ms` (default `200`) delays showing loading chrome so fast responses never flash a skeleton.

```toml
[cms.cache]
default_freshness = "stale-while-revalidate"
s_maxage_seconds = 3600
stale_while_revalidate_seconds = 86400
edge_purge = true
client_persist = true
loading_delay_ms = 200
live_only_slots = ["pricing.*"]
```

```rust,ignore
#[derive(Clone, Copy, Debug, PartialEq, Eq, cms::Slots)]
pub enum PricingSlots {
	#[cms(key = "pricing.pro-monthly", freshness = "live-only")]
	ProMonthly,
}

#[component]
pub fn PricingCard() -> Element {
	cms::Slot::<LivePrice>(PricingSlots::ProMonthly)
		.pending_after_ms(200, || SkeletonText(1))
		.unavailable(|| Text("Live pricing temporarily unavailable").class("text-sm text-slate-500"))
		.render(|price| Text(price.formatted).class("text-3xl font-bold"))
}
```

## Updating content with `lk cms` and MCP (no code deploy)

Manage drafts, live revisions, rollbacks, and pre-deploy slot audits directly from the CLI or any AI agent connected to `lk mcp serve`:

```bash
lk cms init                                                 # initialize .leptoskit/cms-store.json from [cms]
lk cms audit --deny-warnings                                # verify [cms], typed slot enums, lint rules, and orphaned store keys
lk cms set home.hero-title "New headline" --draft           # save a reviewable draft without changing live content
lk cms publish home.hero-title --review-approved            # promote draft to live (enforces [cms.workflow] gates)
lk cms rollback home.hero-title --revision 1                # instant atomic rollback to an earlier revision
lk cms export --out cms-backup.json                         # portable JSON export for backup or self-hosted migration
```

AI agents connected via `lk mcp serve` or `lk mcp http` can call `cms_audit`, `cms_list`, `cms_get`, `cms_set_draft`, `cms_publish` (which fails closed when `allow_agent_publish = false`, preserving the proposed content as an `InReview` draft), and `cms_rollback`.

## Catching broken keys before deployment (`lk lint`)

Run `leptoskit lint --deny-warnings` (or `lk lint --deny-warnings`) before deploying. Four built-in rules inspect your source across the entire project in milliseconds:

- **`cms_no_raw_key`:** flags raw string literals passed to `cms::Slot`, `cms::ImageSlot`, `cms::Region`, or `cms::Zone`. Automatically elevated to `deny` whenever `[cms]` is enabled with `strict_keys = true`.
- **`cms_unused_slot`:** cross-file check that flags any `#[derive(cms::Slots)]` enum variant declared in the project but never referenced anywhere, so stale CMS slots are caught before deploy.
- **`cms_deprecated_slot`:** flags every reference to a variant marked `#[cms(deprecated = "...")]` or `#[deprecated]`, showing its migration guidance.
- **`cms_missing_fallback`:** ensures every `cms::Slot`, `cms::ImageSlot`, `cms::Region`, `cms::Zone`, and `cms::DocumentView` provides `.fallback(...)`, `.empty_if_unpublished()`, `#[cms(fallback = "...")]`, or (for `live-only` slots) `.unavailable(...)` / `.pending(...)` so SSR and slow networks never render broken UI.

See [Linting](23-linting.md#cms-rules) for configuration and per-line allow directives, and [Configuration](03-configuration.md#cms) for every `[cms]` key.

## Platforms and delivery

- **Web (SSR, hydration, islands):** published snapshots render as semantic HTML with zero Canvist editor Wasm downloaded by public readers. Signed-in editors load the lazy Studio bundle on `[cms].studio_path` or inside the LeptosKit Cloud Console.
- **iOS, Android, macOS, Windows, Linux, and terminal:** `cms::RichTextView` and registered `#[derive(cms::Block)]` sections render to native `View`, `Text`, `Heading`, `Image`, `Button`, and `Vector` elements, so publishing a Privacy Policy, changelog, or onboarding update refreshes web and native apps without an app store rebuild.
- **Browser extensions, HarmonyOS (experimental), Meta Quest (experimental), and Wear OS / watchOS (experimental):** consume the same typed published snapshot queries over HTTP/RPC where network access is permitted; authoring Studio remains web-hosted.

## Deployment tracks

`[cms]` works with the same configuration across every deployment track:

- **Managed LeptosKit Cloud (`cloud.leptoskit.dev`):** runs an always-on cluster CMS Hub (`mode = "auto"` or `"cloud"`) so collaborative Canvist editing, scheduled publishes, and MCP updates keep working even while hobby apps sleep (`min = 0`).
- **Self-hosted LeptosKit Cloud:** runs the same cluster CMS Hub on your own cluster configured via `leptoskit_cloud_platform`.
- **One-off self-hosted servers (`lk infra`) and local dev (`lk dev`):** embeds the CMS engine in-process (`mode = "auto"` or `"embedded"`) or runs it as a `[services.cms]` sidecar (`mode = "service"`), using your app's Postgres or SQLite database.

See [Choosing how to deploy](39-choosing-how-to-deploy.md) and [LeptosKit Cloud](41-leptoskit-cloud.md) for deployment details.
