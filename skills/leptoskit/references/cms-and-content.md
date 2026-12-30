# Dynamic Content & CMS (`[cms]`)

Use LeptosKit CMS whenever a user asks for **dynamic content**, **editable website sections** (Privacy Policy, Terms of Use, About Us, hero copy, banners, swappable images), **drag-and-drop composable landing pages (`#[derive(cms::Block)]` + `cms::Zone`)**, **live prices or real-time CMS slots**, **a blog, docs, changelog, landing, or portfolio site** (standalone, `/blog`, or `blog.<domain>`), **Canvist collaborative rich-text / visual Canvas OG editing**, **AI-agent content updates via CLI/MCP without code deploys**, or **self-hosting LeptosKit Cloud / one-off Linux servers with CMS**.

> **REQUIRED — Honest current status (state clearly in every CMS answer):** All six CMS roadmap phases are implemented across the LeptosKit workspace today (`leptoskit_config`, `leptoskit_lint`, `leptoskit_canvist`, `leptoskit_cms`, `leptoskit_cms_macros`, `leptoskit_cms_studio`, `leptoskit_cms_templates`, `leptoskit_cloud` / `leptoskit_cloud_cms`, and full `lk cms` / `lk mcp` / `lk cloud self-host` / `lk cloud launch --template` / `lk cloud eject` / `lk infra init|up` / `lk new --template` CLI support). Note honestly that the new CMS/Canvist crates (`leptoskit_canvist`, `leptoskit_cms`, `leptoskit_cms_macros`, `leptoskit_cms_studio`, `leptoskit_cms_templates`) are workspace crates currently marked `publish = false` pending crates.io placeholder reservation and trusted publishing enrollment (and `leptoskit_cloud_cms` is an internal cluster hub binary).

## Quick decision tree

| What the user wants                                                           | What to put in `leptoskit.toml` / CLI command                                                                                                                                                                                           | Rust pattern to write                                                                                                                                      |
| ----------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Editable legal pages / dynamic sections / swappable images on an existing app | `[cms]` + `[cms.workflow]` (`require_review_for = ["privacy-policy", "terms-of-use"]`, `allow_agent_publish = false`), or `lk cms add legal`                                                                                            | `#[derive(cms::Slots)]` enum + `#[derive(cms::Document)]` singletons + `cms::Slot` / `cms::ImageSlot` / `cms::Region` / `cms::DocumentView` with fallbacks |
| Live prices / stock counts that must NEVER show stale cached data             | `[cms.cache]` with `live_only_slots = ["pricing.*"]` and `loading_delay_ms = 200`                                                                                                                                                       | `#[cms(key = "pricing.pro-monthly", freshness = "live-only")]` + `.pending_after_ms(200, ...)` + `.unavailable(...)` (never serve stale cache)             |
| Drag-and-drop composable landing page sections                                | `[cms]` (Studio Visual Builder edits registered Rust blocks; 0 KiB editor Wasm on public reads)                                                                                                                                         | `#[derive(serde::Serialize, serde::Deserialize, cms::Block)]` structs + `cms::BlockRegistry` + `cms::Zone(LandingZones::Main).fallback(...)`               |
| Existing app + blog on a subdomain (`blog.acme.com`) or path (`/blog`)        | `[cms]` + `[cms.sites.blog]` with **exactly one** of `subdomain = "blog"` or `mount = "/blog"`, plus `template = "blog"` (or `frontend = "<name>"`) or `lk cms add blog --subdomain blog`                                               | `#[derive(cms::Collection)]` (`BlogPost`, `Author`) + `cms::RichTextView` + `og_cards = true`, `rss = true`, `sitemap = true`, `llms_txt = true`           |
| Standalone blog or multi-locale site (`blog.example.com`)                     | Zero-compile Cloud: `lk cloud launch --template blog --domain blog.example.com` (eject anytime via `lk cloud eject blog`); or code-first: `lk new my_blog --template blog` with **`domain = "blog.example.com"`** (NEVER `mount = "/"`) | Official template (`blog` \| `docs` \| `changelog` \| `landing` \| `portfolio`) + typed slot enum for custom regions                                       |
| Safe AI-agent editorial updates & coordinated releases                        | `[cms.workflow]` with `allow_agent_publish = false`, `require_review_for = ["privacy-policy", "terms-of-use"]`; mint `lk cloud token create bot --scope cms_draft` (snake_case!)                                                        | Local MCP (`lk mcp serve` / `http`: 12 `cms_*` tools), hosted MCP (`POST /api/{org}/{project}/{env}/cms-mcp`), and atomic `lk cms release ...`             |
| Self-host your own LeptosKit Cloud (multi-project platform + CMS Hub)         | `lk cloud self-host init --preset single-box` (`single-box` \| `growth` \| `existing-ssh`) + `lk cloud self-host up --dry-run`; point apps via `[cloud] url = "https://..."`                                                            | Identical `[cms] mode = "auto"` config in every deployed app                                                                                               |
| One-off self-hosted Linux server (Hetzner / DigitalOcean) with CMS            | `lk infra init --provider hetzner --domain app.example.com --plugins cms,apm,cache` + `lk infra up --dry-run` (preserves OpenTofu saved-plan checks)                                                                                    | Identical `[cms] mode = "auto"` config (embedded in-process or `[services.cms]` sidecar)                                                                   |

## Golden rules (enforced by `lk lint` and `leptoskit_config`)

1. **NEVER pass raw magic strings to CMS components.**
   - Wrong (fails `cms_no_raw_key`, which automatically defaults to **`deny`** whenever `[cms]` is enabled with `strict_keys = true`):
     ```rust
     cms::ImageSlot("about.office-photo") // ERROR: leptoskit::cms_no_raw_key
     ```
   - Right: declare a typed enum with `#[derive(cms::Slots)]` and pass its variant:
     ```rust
     #[derive(Clone, Copy, Debug, PartialEq, Eq, cms::Slots)]
     pub enum SiteSlots {
     	#[cms(key = "home.hero")]
     	HomeHero,
     	#[cms(key = "about.office-photo", fallback = "/assets/office.webp")]
     	AboutOfficePhoto,
     	#[cms(key = "site.announcement")]
     	SiteAnnouncement,
     	#[cms(key = "pricing.pro-monthly", freshness = "live-only")]
     	PricingProMonthly,
     }
     ```
2. **ALWAYS provide a fallback, empty state, or `live-only` unavailable handler.**
   - Every `cms::Slot`, `cms::ImageSlot`, `cms::Region`, `cms::Zone`, and `cms::DocumentView` MUST include `.fallback(...)`, `.empty_if_unpublished()`, `#[cms(fallback = "...")]`, or (for `live-only` slots) `.unavailable(...)` / `.pending(...)` — otherwise `lk lint` reports `cms_missing_fallback`.
3. **Instant-first caching by default; opt out with `freshness = "live-only"` for prices/rates.**
   - Default `[cms.cache]` uses `default_freshness = "stale-while-revalidate"` + `client_persist = true` (`leptoskit_wire` LKW v1 + LZ4 persistent snapshot) so editorial content and blog posts render **immediately** (`< 1 ms`) from SSR/local cache even on terrible internet or offline, and refresh silently via singleflight coalescing and `ETag` `304 Not Modified`.
   - For data that must **never** show stale values (live prices, inventory, exchange rates), set `#[cms(key = "...", freshness = "live-only")]` AND list keys/prefixes in `[cms.cache].live_only_slots = ["pricing.*"]`. Use `.pending_after_ms(200, || SkeletonText(1))` (or `DelayedLoading(200, LoadingState("..."))`) and `.unavailable(...)` — `loading_delay_ms = 200` prevents skeleton flashes on fast responses.
4. **Two-step deprecated-slot cleanup before `lk lint --deny-warnings`.**
   - `cms_unused_slot` scans cross-file and flags ANY `#[derive(cms::Slots)]` variant that is never referenced anywhere in source (including an already-migrated deprecated variant).
   - Step 1 (during migration): mark the old variant `#[cms(key = "...", deprecated = "Migrate to SiteSlots::NewSlot")]` so `cms_deprecated_slot` flags every remaining call site.
   - Step 2 (once all call sites are migrated): delete the deprecated variant from the enum (and archive/unpublish its CMS entry) so `lk lint --deny-warnings` and `lk cms audit --deny-warnings` pass with **zero** `cms_unused_slot` warnings. Only silence temporarily with `// leptoskit-lint: allow(cms_unused_slot)` during a rollout window.
5. **Use idiomatic LeptosKit builder syntax, supported Tailwind classes, and accessibility.**
   - Write UI trees with `View().class("...").child(...)`, `Heading(1, "...")`, `Text("...")`, PascalCase `#[component]` functions, and `.accessibility_label("...")` on `cms::ImageSlot` / `Image`. **NEVER use `view!` macros.**
   - Only use Tailwind classes supported by LeptosKit's compiler (unsupported utilities panic at render time): **NEVER use `object-cover` / `object-*`**, and remember `hover:` may only change colors, opacity, and cursor (**NEVER `hover:underline`**).
6. **Zero editor Wasm on public pages.**
   - Public pages render `cms::DocumentView`, `cms::Slot`, `cms::ImageSlot`, `cms::Region`, `cms::Zone`, and `cms::RichTextView` via pure SSR/native elements (0 KiB of Canvist editor or `leptoskit_cms_studio` Wasm). Only signed-in editors visiting `[cms].studio_path` or the Cloud Console load the lazy 6-tab Studio (`Documents`, `Slots`, `Visual Builder`, `Releases`, `Media`, `Redirects`).
7. **Use exact snake_case Cloud CMS token scopes (`cms_read`, `cms_draft`, `cms_publish`).**
   - `lk cloud token create` accepts `--scope cms_read`, `--scope cms_draft`, and `--scope cms_publish` (**snake_case**, NEVER `cms:read` or `cms:draft`). CMS scopes grant zero `deploy`, `secrets`, `publish`, or `billing` permissions.

## Complete `leptoskit.toml` recipes (`[cms]`)

Every table in `leptoskit.toml` uses `deny_unknown_fields`: **never invent keys**.

- Theme tokens live under **`[theme.colors]`** and **`[theme.lengths]`** (NEVER bare `[theme] primary = ...`).
- `[cms.workflow].require_review_for` takes **exact lowercase kebab-case slugs only** (`"privacy-policy"`, `"terms-of-use"`) — **NEVER use `*` wildcards or dotted keys** (only `[cms.cache].live_only_slots` supports `prefix.*` wildcards).
- **Subdomain vs. standalone domain vs. mount (`[cms.sites.<name>]`):**
  - Attaching a blog to an existing Cloud app's apex domain (`acme.com` -> `blog.acme.com`): prefer **`subdomain = "blog"`** (and `lk cms add blog --subdomain blog`).
  - Standalone site on its own host (`blog.example.com`): use **`domain = "blog.example.com"`**.
  - Subpath on the main app (`acme.com/blog`): use **`mount = "/blog"`**. **NEVER write `mount = "/"`**.
- **Never hand-write `[infra]` or invent `[infra.plugins.cms]` / `[infra.plugins.cache]` / `[infra] provider = ...`:** run `lk infra init --provider hetzner --domain app.example.com --plugins cms,apm,cache` to generate the validated `[infra]` (`compute = "hetzner"` + required managed fields), `[infra.services]` (`cache = true`, `relay = false`), `[infra.plugins.apm]` (`version = 1`, `environment = "production"` — NOT `enabled = true`), and top-level `[cms]` tables automatically.

### Recipe A: App + subdomain blog + live-only pricing + environment bindings

```toml
[cloud]
project = "acme-site"

[cloud.environments.production]
domains = ["acme.com"]

[theme.colors]
brand = "#2563eb"
surface = "#ffffff"
ink = "#0f172a"

[cms]
enabled = true # default true when [cms] is present
mode = "auto" # "auto" | "embedded" | "service" | "cloud" ("cloud" requires [cloud])
studio_enabled = true # set false in prod if editing only in Cloud Console
studio_path = "/_leptoskit/cms" # must start with `/`, no trailing `/`, no reserved prefix
# space = "acme-shared"         # optional shared org-level CMS space slug
locales = ["en", "fr"] # non-empty lowercase BCP-47 tags
default_locale = "en" # must be listed in `locales`
strict_keys = true # elevates `cms_no_raw_key` to `deny` unless overridden in `[lint.rules]`

[cms.workflow]
require_review_for = ["privacy-policy", "terms-of-use"]
allow_agent_publish = false # keep false so agents create reviewable drafts by default

[cms.media]
bucket = "cms-media" # valid slug
max_upload_mb = 25 # 1..=512
formats = ["avif", "webp"] # non-empty: "avif" | "webp" | "png" | "jpeg"
strip_exif = true # strips GPS/camera metadata on upload

[cms.cache]
default_freshness = "stale-while-revalidate" # "stale-while-revalidate" | "max-stale" | "live-only" | "immutable"
s_maxage_seconds = 3600
stale_while_revalidate_seconds = 86400
edge_purge = true # Cloudflare Cache-Tag purge on publish/rollback
client_persist = true # local LKW+LZ4 snapshot cache for instant loads on slow/offline connections
loading_delay_ms = 200 # 0..=5000 anti-flash delay before showing skeletons on live-only slots
live_only_slots = [
	"pricing.*",
] # slot keys or `prefix.*` wildcards that NEVER serve stale cache

[cms.environments]
preview = "mirror-production" # "mirror-production" | "fork-production" | "isolated"
staging = "fork-production"

[cms.sites.blog]
subdomain = "blog" # EXACTLY ONE of: `subdomain`, `domain`, or `mount`
template = "blog" # built-in ("blog" | "docs" | "changelog" | "landing" | "portfolio") or https:// URL; mutually exclusive with `frontend`
collections = ["posts", "authors"]
theme = "inherit" # "inherit" (uses [theme]) | "custom"
og_cards = true # auto-renders 1200x630 og:image PNGs via Canvist CanvasArtboard
rss = true
sitemap = true
llms_txt = true
```

### Recipe B: Standalone multi-locale blog (portable across Cloud and self-hosted)

```toml
[app]
name = "editorial_blog"
display_name = "Editorial Blog"
platforms = ["web"]
render = "ssr"

[cms]
mode = "auto" # works identically on LeptosKit Cloud, self-hosted Cloud, `lk infra`, and `lk dev`
locales = ["en", "fr", "de"]
default_locale = "en"
strict_keys = true

[cms.media]
bucket = "blog-media"
max_upload_mb = 20
formats = ["avif", "webp"]
strip_exif = true

[cms.cache]
default_freshness = "stale-while-revalidate"
s_maxage_seconds = 3600
stale_while_revalidate_seconds = 86400
edge_purge = true
client_persist = true

[cms.sites.blog]
domain = "blog.example.com" # standalone blog uses `domain` (NEVER `mount = "/"`)
template = "blog"
collections = ["posts", "authors"]
theme = "inherit"
og_cards = true
rss = true
sitemap = true
llms_txt = true
```

### Critical validation rules (never violate these in `leptoskit.toml`)

- `cms.mode = "cloud"` **requires** a `[cloud]` table. Prefer `mode = "auto"` so the same config works in `lk dev`, `lk infra`, self-hosted Cloud, and managed LeptosKit Cloud.
- `cms.default_locale` **must** appear in `cms.locales` (lowercase BCP-47 tags only, no duplicates).
- `cms.studio_path` and `cms.sites.<name>.mount` must start with `/`, **cannot be `/`**, cannot have a trailing `/`, and cannot overlap `/pkg`, `/api`, `/live`, `/_leptoskit/services`, or each other.
- Each `[cms.sites.<name>]` must specify **exactly one** of `subdomain`, `domain`, or `mount`.
- Each `[cms.sites.<name>]` cannot specify both `template` and `frontend`; if `frontend` is set, it must exist in `[frontends]`. Built-in templates are `"blog"`, `"docs"`, `"changelog"`, `"landing"`, and `"portfolio"`.
- `cms.cache.loading_delay_ms` must be `0..=5000`; `cms.cache.live_only_slots` accepts lowercase slot keys (`pricing.pro-monthly`) or prefix wildcards (`pricing.*`).
- Unknown keys fail validation immediately (`deny_unknown_fields`).

## Idiomatic Rust patterns

### Dynamic sections, images, live-only price, and singleton legal pages

```rust
use leptoskit::prelude::*;
use leptoskit_cms as cms;

#[derive(Clone, Copy, Debug, PartialEq, Eq, cms::Slots)]
pub enum SiteSlots {
	#[cms(key = "about.office-photo", fallback = "/assets/office.webp")]
	AboutOfficePhoto,
	#[cms(key = "site.announcement")]
	SiteAnnouncement,
	#[cms(key = "pricing.pro-monthly", freshness = "live-only")]
	PricingProMonthly,
}

#[derive(Clone, Debug, cms::Document)]
#[cms(singleton, slug = "privacy-policy", title = "Privacy Policy")]
pub struct PrivacyPolicy {
	pub effective_date: cms::Date,
	pub summary: String,
	pub body: cms::RichText, // Canvist rich-text AST
}

#[derive(Clone, Debug, cms::Document)]
#[cms(singleton, slug = "terms-of-use", title = "Terms of Use")]
pub struct TermsOfUse {
	pub effective_date: cms::Date,
	pub body: cms::RichText,
}

#[component]
pub fn AboutSection() -> Element {
	View()
		.class("gap-6 p-6")
		.child(cms::Region(SiteSlots::SiteAnnouncement).empty_if_unpublished())
		.child(
			cms::ImageSlot(SiteSlots::AboutOfficePhoto)
				.accessibility_label("Our team workspace")
				.class("w-full rounded-xl"),
		)
		.child(
			cms::Slot::<LivePrice>(SiteSlots::PricingProMonthly)
				.pending_after_ms(200, || SkeletonText(1))
				.unavailable(|| Text("Live price unavailable").class("text-sm text-slate-500"))
				.render(|price| Text(price.formatted).class("text-2xl font-bold")),
		)
}

#[component]
pub fn PrivacyPolicyPage() -> Element {
	cms::DocumentView::<PrivacyPolicy>::new()
		.fallback(|| default_privacy_policy())
		.render(|doc| {
			View()
				.class("mx-auto max-w-3xl gap-4 px-6 py-12")
				.child(Heading(1, "Privacy Policy").class("text-3xl font-bold"))
				.child(
					Text(format!("Effective {}", doc.effective_date))
						.class("text-sm text-slate-500"),
				)
				.child(cms::RichTextView(&doc.body))
		})
}
```

### Typed blog collection & drag-and-drop composable blocks (`#[derive(cms::Block)]` + `cms::Zone`)

```rust
use leptoskit::prelude::*;
use leptoskit_cms as cms;
use serde::Deserialize;
use serde::Serialize;

#[derive(Clone, Debug, cms::Collection)]
#[cms(slug = "posts", title = "Blog Posts", route = "/posts/{slug}", localized)]
pub struct BlogPost {
	#[cms(required, max_len = 140)]
	pub title: String,
	#[cms(slug_from = "title", unique, auto_redirect_on_rename)]
	pub slug: cms::Slug,
	pub excerpt: String,
	pub cover: Option<cms::MediaRef>,
	pub tags: Vec<String>,
	pub body: cms::RichText,
	pub og_scene: Option<cms::CanvasScene>,
}

#[derive(Clone, Debug, Serialize, Deserialize, cms::Block)]
#[cms(block = "hero_banner", title = "Hero Banner")]
pub struct HeroBanner {
	pub eyebrow: String,
	pub headline: String,
	pub cta_label: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, cms::Slots)]
pub enum LandingZones {
	#[cms(key = "landing.main")]
	Main,
}

#[component]
pub fn LandingPage() -> Element {
	cms::Zone(LandingZones::Main)
		.fallback(|| default_landing_sections())
		.render(|sections| View().class("gap-12").children(sections))
}
```

## Full `lk cms` CLI & 12 MCP tools (no code deploy)

```bash
# Bootstrap, scaffold, and audit
lk cms init                                                           # initializes .leptoskit/cms-store.json from [cms]
lk cms add blog --subdomain blog                                      # adds [cms.sites.blog] (or docs|changelog|landing|portfolio|legal) + src/cms_slots.rs
lk cms audit --deny-warnings                                          # validates [cms], typed slot enums, 4 CMS lint rules, and orphaned store keys
lk cms schema check                                                   # checks typed #[derive(cms::Slots)] against stored keys
lk cms schema export --out cms-schema.json                            # exports discovered typed slot schema as JSON
lk cms studio --print                                                 # prints configured Studio URL ([cms].studio_path)

# Entries, drafts, diffs, previews, publishing, and rollback
lk cms list                                                           # lists published entries & pending drafts
lk cms get home.hero                                                  # reads entry with default-locale fallback and revision history
lk cms set home.hero "New headline" --draft                           # saves reviewable text draft without changing live content
lk cms set privacy-policy "# Privacy Policy..." --kind rich-text --draft # saves a singleton rich-text document draft (use `set`, NOT `create`)
lk cms create posts launch-day --title "Launch Day" --body "# Hello"  # creates a collection entry (REQUIRES BOTH `<collection>` and `<slug>` -> `posts.launch-day`)
lk cms update home.hero "Updated headline" --draft                    # updates an existing entry (fails if key does not exist)
lk cms diff home.hero                                                 # diffs live revision vs pending draft (or --from-revision / --to-revision)
lk cms history home.hero                                              # prints immutable revision history
lk cms preview home.hero --origin https://acme.com --ttl-seconds 3600 # mints HMAC-SHA256 signed preview URL (private, no-store + noindex, nofollow)
lk cms publish home.hero --review-approved                            # promotes draft live (enforces allow_agent_publish & require_review_for)
lk cms unpublish home.hero                                            # unpublishes entry while keeping immutable revision history
lk cms rollback home.hero --revision 1                                # instant atomic rollback to an earlier immutable revision

# Atomic Content Releases & scheduled publishing
lk cms release create q2-launch                                       # creates a named draft Content Release
lk cms release add q2-launch home.hero "Q2 Release"                   # stages coordinated slot/doc edits inside the release
lk cms release schedule q2-launch --at 2027-01-15T09:00:00Z           # schedules UTC release publication (RFC 3339)
lk cms release publish q2-launch --review-approved                    # atomically publishes every staged entry (enforces workflow across all keys)
lk cms release rollback q2-launch                                     # atomically reverts every entry to its exact pre-release revision

# 301 Redirects, verified media, and cross-environment portability
lk cms redirect add /posts/old-slug /posts/new-slug                   # adds 301 redirect with chain flattening & cycle rejection
lk cms redirect list                                                  # lists configured 301 redirects
lk cms redirect remove /posts/old-slug                                # removes a redirect
lk cms media register hero-photo https://cdn.example.com/hero.webp --alt "Workspace" --mime-type image/webp # rejects image/svg+xml XSS
lk cms media list                                                     # lists registered media assets
lk cms media remove hero-photo                                        # refuses removal if still referenced by any live or historical revision
lk cms export --out cms-backup.json                                   # portable JSON snapshot (compatible with leptoskit_cms::FileCmsOrigin)
lk cms import cms-backup.json                                         # atomic snapshot import across Cloud / self-hosted / local
lk cms promote --from staging.json --to prod.json --dry-run           # previews (or applies without --dry-run) cross-environment promotion
```

### MCP tools & remote MCP endpoints (`2026-07-28`)

- **Local developer MCP (`lk mcp serve` / `lk mcp http`):** exposes all **12 CMS tools**: `cms_audit`, `cms_list`, `cms_get`, `cms_set_draft`, `cms_publish` (fails closed as an `InReview` draft when `allow_agent_publish = false`), `cms_rollback`, `cms_search`, `cms_diff`, `cms_history`, `cms_create_preview_url`, `cms_release_publish`, and `cms_redirect_add`.
- **Hosted Cloud Streamable HTTP MCP (`2026-07-28`):** `POST /api/{org}/{project}/{env}/cms-mcp` (authenticated with `cms_read` / `cms_draft` / `cms_publish` Cloud tokens).
- **Embedded / self-hosted Streamable HTTP MCP:** `/_leptoskit/cms/mcp`.

### Editorial RBAC, CRDT collaboration & Cloud token scopes

- **Editorial roles (`leptoskit_cloud::cms::EditorialRole`):** `Owner`, `Admin`, `Developer`, `Editor` (can edit and publish CMS content without code/deploy/secrets access), `Author` (can create/edit own drafts only), and `Viewer` (read-only).
- **Scoped Cloud tokens (snake_case!):**
  ```bash
  lk cloud token create content-agent --scope cms_draft                    # draft-only AI agent (zero deploy/secrets/publish access)
  lk cloud token create editorial-ci --scope cms_read --scope cms_publish  # read + publish only (isolated from deploy/secrets/billing)
  ```
- **Concurrent CRDT editing:** `leptoskit_canvist::CollabRoom` stores `CVDL` deltas and `CVSN` snapshots guarded by `DecodeLimits::relay_default()`, so humans in Studio and AI agents over MCP edit the same draft simultaneously without overwriting each other.

## Three deployment tracks & zero-compile templates

The exact same `[cms]` config works across all three tracks, and `lk cms export` / `lk cms import` / `lk cms promote` move content freely between them:

1. **Managed LeptosKit Cloud (`cloud.leptoskit.dev`):**
   - Zero-compile template launch: `lk cloud launch --template blog --domain blog.example.com` (supports `blog`, `docs`, `changelog`, `landing`, `portfolio`).
   - Eject to full Rust source anytime: `lk cloud eject blog` (or start code-first with `lk new my_blog --template blog`).
   - Always-on cluster CMS Hub (`leptoskit-cloud-cms`) keeps Studio, scheduled Content Releases, and `cms-mcp` online even while hobby apps sleep (`min = 0`).
   - **Spend-cap safety:** exceeding a monthly spend cap returns `402 Payment Required` on CMS writes while public reads and `/export` remain live so sites stay online and data is never held hostage.
2. **Self-hosted LeptosKit Cloud (`lk cloud self-host`):**
   - Run your own control plane, workers, notifications hub, and CMS Hub:
     ```bash
     lk cloud self-host init --preset single-box --name my-cloud --domain cloud.example.com --apps-domain apps.example.com
     lk cloud self-host up --config cloud-platform.toml --dry-run
     ```
   - Presets: `single-box` (single Hetzner Cloud box), `growth` (multi-node Hetzner cluster), `existing-ssh` (bring-your-own Ubuntu 24.04 x86-64 host with `provider = "existing"`). Point apps to it with `[cloud] url = "https://cloud.example.com"`.
3. **One-off self-hosted Linux server (`lk infra`) & local dev (`lk dev`):**
   - Generate validated `[infra]` + `[cms]` config without storing any credentials in TOML:
     ```bash
     lk infra init --provider hetzner --domain app.example.com --plugins cms,apm,cache
     lk infra up --dry-run
     ```
   - Providers: `hetzner` (`HCLOUD_TOKEN`), `digitalocean` (`DIGITALOCEAN_TOKEN`). Plugins: `cms`, `apm`, `cache`, `relay`. `lk infra up` preserves OpenTofu saved-plan verification.

## Production edge-case checklist

- **Subdomain DNS verification:** custom subdomains on LeptosKit Cloud verify ownership via a TXT record at `_leptoskit-zone.<apex>` and reject reserved platform domains (`leptoskit.dev`, `leptoskit.app`, `localhost`).
- **Canonical SEO & feeds:** primary custom domains drive `<link rel="canonical">`, localized `<link rel="alternate" hreflang="...">` + `x-default`, `/rss.xml`, `/atom.xml`, `/feed.json`, `/sitemap.xml`, and `/llms.txt`; preview/default `*.leptoskit.app` hosts emit `X-Robots-Tag: noindex`.
- **Signed draft previews:** `lk cms preview` / `PreviewSigner` issues time-limited HMAC-SHA256 URLs that set an `HttpOnly`, `SameSite=Lax` cookie forcing `Cache-Control: private, no-store` and `X-Robots-Tag: noindex, nofollow` so draft content never leaks into CDN caches or search indexes.
- **301 slug redirects:** renaming a published slug registers a `301` redirect with transitive chain flattening and cycle rejection (`lk cms redirect add` / `cms_redirect_add`).
- **Media & XSS safety:** Canvist ASTs never emit raw HTML and allowlist only `https:`, `http:`, `mailto:`, and relative `/` URLs (`javascript:` is stripped); `MediaPipeline` / `lk cms media register` checks magic bytes, strips EXIF, rejects `image/svg+xml` XSS payloads, serves with `X-Content-Type-Options: nosniff` + `Content-Security-Policy: default-src 'none'; sandbox`, and blocks GC deletion of any asset still referenced by a live or historical revision.
- **Schema evolution:** entries carry `schema_version`; unknown rich-text blocks or extra fields degrade gracefully without crashing SSR; run `lk cms schema check` and `lk cms audit --deny-warnings` in CI before deploying.
- **Environment content bindings (`[cms.environments]`):** set `preview = "mirror-production"` (read-only live copy for PR previews), `staging = "fork-production"` (isolated editable fork seeded from production), or `"isolated"` (blank store), and promote reviewed staging edits with `lk cms promote --from ... --to ... --dry-run`.
