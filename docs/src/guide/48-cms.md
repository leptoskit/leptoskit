# Dynamic content and CMS

> **Current status:** All six CMS roadmap phases are implemented across the workspace: `[cms]` config validation and JSON schemas (`leptoskit_config`), all four pre-deploy static lint rules (`leptoskit_lint`), collaborative Canvist CRDT + visual Canvas OG card rendering (`leptoskit_canvist`), the instant-first `leptoskit_cms` / `leptoskit_cms_macros` runtime (`#[derive(cms::Slots)]`, `Document`, `Collection`, `Block`, SWR + LKW/LZ4 caching, strict `live-only` enforcement, Content Releases, search, signed previews, media pipeline, and Axum + MCP `2026-07-28` server routes), lazy-loaded `leptoskit_cms_studio` UI, official `leptoskit_cms_templates` (`blog`, `docs`, `changelog`, `landing`, `portfolio`), multi-tenant `leptoskit_cloud` / `leptoskit_cloud_cms` hub + editorial RBAC + `cms_read`/`cms_draft`/`cms_publish` token scopes, and full `lk cms`, `lk mcp`, `lk cloud self-host`, `lk cloud launch --template`, `lk cloud eject`, `lk new --template`, and `lk infra init|up` CLI ergonomics. The new workspace crates (`leptoskit_canvist`, `leptoskit_cms`, `leptoskit_cms_macros`, `leptoskit_cms_studio`, `leptoskit_cms_templates`, `leptoskit_cloud_cms`) remain `publish = false` pending crates.io placeholder reservation and trusted publishing enrollment.

Hardcoding legal pages, marketing copy, hero images, or blog posts in Rust source forces a full code build and deployment every time a teammate fixes a typo or updates a privacy policy. LeptosKit CMS replaces static regions with database-backed content edited collaboratively through **Canvist** (rich text, inline Ink drawings, and visual Canvist Canvas scenes) or by AI agents over **CLI and MCP**, while keeping compile-time Rust safety and zero editor Wasm on public pages.

## Three ways to use LeptosKit CMS

### 1. Dynamic sections and legal pages on an existing app

Add `[cms]` to `leptoskit.toml` (or run `lk cms add legal`) so editors and AI agents can update Privacy Policy, Terms of Use, About Us copy, banners, and images without redeploying code:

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

Attach a blog (or docs, changelog, landing, or portfolio site) directly inside the same `leptoskit.toml` under `[cms.sites.<name>]` (or run `lk cms add blog --subdomain blog` / `lk cms add blog --mount /blog`). Choose **exactly one** placement per site: `subdomain`, `domain`, or `mount`.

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
og_cards = true # auto-renders 1200x630 OpenGraph PNGs via Canvist CanvasArtboard
rss = true
sitemap = true
llms_txt = true
```

### 3. A standalone blog or multi-locale content site

Launch a zero-compile official template straight onto LeptosKit Cloud (`lk cloud launch --template blog --domain blog.example.com`) and eject to Rust source later whenever you want (`lk cloud eject blog`), or scaffold a standalone repository from day one with `lk new my_blog --template blog`:

```toml
[cms]
mode = "auto"
locales = ["en", "fr", "de"]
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
domain = "blog.example.com" # standalone sites use `domain` (never `mount = "/"`)
template = "blog"
```

## Type-safe slot enums, documents, collections, and drag-and-drop blocks

Magic string keys like `cms::ImageSlot("about.office-photo")` silently drift when pages are refactored, leaving dead entries in the database or typos that only fail after deployment. LeptosKit CMS uses **typed Rust enums** deriving `cms::Slots`, structured structs deriving `cms::Document` / `cms::Collection`, and composable page sections deriving `cms::Block`:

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
	#[cms(key = "landing.main")]
	LandingMain,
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

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize, cms::Block)]
#[cms(block = "hero_banner", title = "Hero Banner")]
pub struct HeroBanner {
	pub eyebrow: String,
	pub headline: String,
	pub cta_label: String,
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
		.child(
			cms::Zone(SiteSlots::LandingMain)
				.fallback(|| default_landing_sections())
				.render(|sections| View().class("gap-10").children(sections)),
		)
}
```

## Canvist collaborative editing, Canvas OG cards, and lazy Studio

- **Real-time Canvist CRDT editing:** `leptoskit_canvist::CollabRoom` persists incremental `CVDL` deltas and compacted `CVSN` snapshots guarded by `DecodeLimits::relay_default()`, with live presence cursors and anchored review comments. Humans editing in Studio and AI agents patching drafts over MCP merge cleanly without clobbering each other's changes.
- **Visual Canvas artboards and automatic OG cards:** `leptoskit_canvist::CanvasArtboard` supports `{{post.title}}` / `{{site.domain}}` template bindings, XML-safe SVG export, and deterministic `1200×630` RGBA PNG rendering (`render_og_png`) for social share cards when `og_cards = true`.
- **Lazy-loaded Studio (`leptoskit_cms_studio`):** provides six workspace tabs — **Documents**, **Slots**, **Visual Builder**, **Content Releases**, **Media**, and **Redirects** — mounted only at `[cms].studio_path` (default `/_leptoskit/cms`) or inside the LeptosKit Cloud Console. Public readers download **0 KiB** of Canvist editor or Studio Wasm.

## Instant-first caching, live-only data, and loading states

Waiting on a network round-trip before rendering page copy makes a site feel sluggish—especially on mobile or poor connections. LeptosKit CMS defaults to **instant-first rendering**:

- **Default (`stale-while-revalidate` + `client_persist = true`):** published blog posts, legal pages, and marketing sections render **immediately** (`< 1 ms`) from SSR HTML or the persisted local `leptoskit_wire` (`LKW v1 + LZ4`) snapshot cache, even on terrible internet or offline, and update silently in the background via singleflight coalescing and `ETag` `304 Not Modified`.
- **Never-stale data (`freshness = "live-only"`):** values like **live prices, inventory counts, or exchange rates** must **never** show stale cached data because users make decisions on outdated numbers. Mark those slots `freshness = "live-only"` (or list them in `[cms.cache].live_only_slots`) so they structurally bypass L0/L1 persistence and stale edge caches, and handle loading/failure with `.pending_after_ms(...)` and `.unavailable(...)`.
- **No skeleton flash on fast loads:** LeptosKit provides `Skeleton(width, height)`, `SkeletonCircle(diameter)`, `SkeletonText(lines)`, `ActivityIndicator`, `LoadingState(label)`, and zero-JS anti-flash `DelayedLoading(delay_ms, child)`, keeping skeleton loaders as a delayed last resort. For `live-only` slots, `[cms.cache].loading_delay_ms` (default `200`) prevents flashing a skeleton when responses arrive quickly.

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

## Official templates, SEO, feeds, redirects, and media safety

`leptoskit_cms_templates` ships five official templates (`blog`, `docs`, `changelog`, `landing`, `portfolio`) that inherit `[theme]` tokens from `leptoskit.toml` and automatically emit:

- Canonical `<link rel="canonical">`, localized `<link rel="alternate" hreflang="...">` + `x-default`, `X-Robots-Tag: noindex` on `*.leptoskit.app` staging/preview hosts, OpenGraph / Twitter meta tags, and JSON-LD structured data.
- Automatic RSS 2.0 (`/rss.xml`), Atom (`/atom.xml`), JSON Feed (`/feed.json`), XML Sitemap (`/sitemap.xml`), and LLM-readable index (`/llms.txt`).
- Automatic `301` redirects on slug renames with chain flattening and cycle rejection (`lk cms redirect add /posts/old /posts/new`).
- Verified media uploads (`lk cms media register` / `MediaPipeline`) that check magic bytes, strip EXIF, reject SVG XSS payloads (`image/svg+xml`), serve with `X-Content-Type-Options: nosniff` + sandbox CSP, and block deleting assets still referenced by historical revisions.

## Editorial roles, scoped tokens, CLI, and MCP (no code deploy)

Manage drafts, atomic multi-entry Content Releases, signed previews, redirects, media, rollbacks, and environment promotions directly from `lk cms` or any AI agent connected via MCP:

```bash
lk cms init                                                           # initialize .leptoskit/cms-store.json from [cms]
lk cms add blog --subdomain blog                                      # add [cms.sites.blog] and scaffold src/cms_slots.rs
lk cms audit --deny-warnings                                          # verify [cms], typed slot enums, lint rules, and orphaned store keys
lk cms set home.hero "New headline" --draft                           # save a reviewable draft without changing live content
lk cms create posts launch-day --title "Launch Day" --body "# Hello"  # create a structured collection document
lk cms diff home.hero                                                 # inspect live vs pending draft changes
lk cms preview home.hero --origin https://acme.com --ttl-seconds 3600 # mint HMAC-SHA256 signed preview URL (no-store, noindex)
lk cms publish home.hero --review-approved                            # promote draft to live (enforces [cms.workflow] gates)
lk cms release create q2-launch                                       # create an atomic multi-entry Content Release
lk cms release add q2-launch home.hero "Q2 Release"                   # stage multiple coordinated changes into the release
lk cms release schedule q2-launch --at 2027-01-15T09:00:00Z           # schedule UTC release publication
lk cms release publish q2-launch --review-approved                    # atomically publish every staged entry
lk cms release rollback q2-launch                                     # atomically revert every entry to pre-release revisions
lk cms redirect add /posts/old-slug /posts/new-slug                   # add 301 redirect with cycle detection
lk cms media register hero-photo https://cdn.example.com/hero.webp --alt "Studio" --mime-type image/webp
lk cms promote --from staging.json --to prod.json --dry-run           # preview cross-environment content promotion
lk cms schema check                                                   # compare typed #[derive(cms::Slots)] against stored keys
lk cms rollback home.hero --revision 1                                # instant atomic rollback to an earlier revision
lk cms export --out cms-backup.json                                   # portable JSON export for backup or migration
```

- **Local developer MCP (`lk mcp serve` / `lk mcp http`):** exposes 12 CMS tools — `cms_audit`, `cms_list`, `cms_get`, `cms_set_draft`, `cms_publish` (fails closed as `InReview` when `allow_agent_publish = false`), `cms_rollback`, `cms_search`, `cms_diff`, `cms_history`, `cms_create_preview_url`, `cms_release_publish`, and `cms_redirect_add`.
- **Hosted & embedded remote MCP `2026-07-28`:** exposed over Streamable HTTP at `POST /api/{org}/{project}/{env}/cms-mcp` on LeptosKit Cloud and `/_leptoskit/cms/mcp` on embedded/self-hosted deployments.
- **Least-privilege editorial RBAC & tokens:** non-developer roles (`Editor`, `Author`, `Viewer`) and scoped Cloud tokens (`lk cloud token create content-bot --scope cms_draft` or `--scope cms_read` / `--scope cms_publish`) keep content agents strictly isolated from `deploy`, `secrets`, `publish`, and billing operations.
- **Spend-cap safety:** if a Cloud organization exceeds its monthly spend cap, CMS writes return `402 Payment Required` while public reads and `/export` stay online so live sites never go dark and content can always be exported.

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

`[cms]` works with the exact same `leptoskit.toml` configuration across all three deployment tracks, and `lk cms export` / `lk cms import` migrates content freely between them:

1. **Managed LeptosKit Cloud (`cloud.leptoskit.dev`):** runs the always-on multi-tenant cluster CMS Hub (`mode = "auto"` or `"cloud"`) so collaborative Canvist editing, scheduled Content Releases, and MCP updates keep working even while hobby apps sleep (`min = 0`). Launch official templates directly with `lk cloud launch --template blog --domain blog.example.com` and eject to Rust source anytime with `lk cloud eject blog`.
2. **Self-hosted LeptosKit Cloud (`lk cloud self-host`):** run the exact same control plane, workers, notifications hub, and CMS Hub on your own Hetzner Cloud or SSH Linux box. Generate a validated `cloud-platform.toml` with `lk cloud self-host init --preset single-box` (`single-box`, `growth`, or `existing-ssh`), inspect the deployment plan with `lk cloud self-host up --dry-run`, and point apps at your instance via `[cloud].url`.
3. **One-off self-hosted servers (`lk infra`) and local dev (`lk dev`):** scaffold a Hetzner or DigitalOcean deployment with optional built-in plugins via `lk infra init --provider hetzner --domain app.example.com --plugins cms,apm,cache`, review the plan with `lk infra up --dry-run` (preserving OpenTofu saved-plan checks), and run the CMS engine embedded in-process (`mode = "auto"` / `"embedded"`) or as a sidecar (`mode = "service"`).

See [Choosing how to deploy](39-choosing-how-to-deploy.md) and [LeptosKit Cloud](41-leptoskit-cloud.md) for deployment details.
