# Dynamic Content & CMS (`[cms]`)

Use LeptosKit CMS whenever a user asks for **dynamic content**, **editable website sections** (Privacy Policy, Terms of Use, About Us, hero copy, banners, images), **live prices or real-time CMS slots**, **a blog** (standalone, `/blog`, or `blog.<domain>`), **Canvist collaborative rich-text / visual editing**, or **AI-agent content updates via CLI/MCP without code deploys**.

> **REQUIRED — Honest current status (always tell the user in every CMS answer):** `[cms]` config parsing/validation in `leptoskit_config`, the JSON schema (`leptoskit.v0.schema.json`), all four static CMS lint rules in `leptoskit_lint`, the `leptoskit_cms` / `leptoskit_cms_macros` workspace runtime crates (`DelayedLoading`, instant SWR + LKW/LZ4 cache, strict `live-only` enforcement), the `cms` benchmark suite, and local `lk cms` CLI + `lk mcp` `cms_*` developer tools are **live today** (note `leptoskit_cms` and `leptoskit_cms_macros` are workspace crates with `publish = false` pending crates.io placeholder publish). Lazy Canvist Studio Wasm UI and the hosted LeptosKit Cloud CMS Hub are **rolling out next** — ALWAYS state this clearly so users know what runs right now vs. what ships in the next slices.

## Quick decision tree

| What the user wants                                                           | What to put in `leptoskit.toml`                                                                                                                                              | Rust pattern to write                                                                                                                                      |
| ----------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Editable legal pages / dynamic sections / swappable images on an existing app | `[cms]` + `[cms.workflow]` (`require_review_for = ["privacy-policy", "terms-of-use"]`, `allow_agent_publish = false`)                                                        | `#[derive(cms::Slots)]` enum + `#[derive(cms::Document)]` singletons + `cms::Slot` / `cms::ImageSlot` / `cms::Region` / `cms::DocumentView` with fallbacks |
| Live prices / stock counts that must NEVER show stale cached data             | `[cms.cache]` with `live_only_slots = ["pricing.*"]` and `loading_delay_ms = 200`                                                                                            | `#[cms(key = "pricing.pro-monthly", freshness = "live-only")]` + `.pending_after_ms(200, ...)` + `.unavailable(...)` (never serve stale cache)             |
| Existing app + blog on a subdomain (`blog.acme.com`) or path (`/blog`)        | `[cms]` + `[cms.sites.blog]` with **exactly one** of `subdomain = "blog"` or `mount = "/blog"`, plus `template = "blog"` (or `frontend = "<name>"`)                          | Optional `#[derive(cms::Collection)]` (`BlogPost`, `Author`) + `cms::Query::<BlogPost>`                                                                    |
| Pure standalone blog on its own domain (`blog.example.com`)                   | `[cms]` with `mode = "auto"`, `locales`, `default_locale`, `[cms.media]`, `[cms.cache]`, and `[cms.sites.blog]` with **`domain = "blog.example.com"`** (NEVER `mount = "/"`) | Template-backed site (`template = "blog"`) + typed slot enum for any custom hero/banner regions                                                            |

## Golden rules (enforced by `lk lint`)

1. **NEVER pass raw magic strings to CMS components.**
   - Wrong (fails `cms_no_raw_key`, which defaults to **`deny`** whenever `[cms]` is enabled with `strict_keys = true`):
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
   - Default `[cms.cache]` uses `default_freshness = "stale-while-revalidate"` + `client_persist = true` so editorial content and blog posts render **immediately** (`0 ms`) from SSR/local cache even on terrible internet or offline, and refresh silently in the background with zero skeleton flash.
   - For data that must **never** show stale values (live prices, inventory, exchange rates), set `#[cms(key = "...", freshness = "live-only")]` and list keys/prefixes in `[cms.cache].live_only_slots = ["pricing.*"]`. Use `.pending_after_ms(200, || SkeletonText(1))` and `.unavailable(...)` — `loading_delay_ms = 200` prevents skeleton flashes on fast responses.
4. **Two-step deprecated-slot cleanup before `lk lint --deny-warnings`.**
   - `cms_unused_slot` scans cross-file and flags ANY `#[derive(cms::Slots)]` variant that is never referenced anywhere in source (including an already-migrated deprecated variant).
   - Step 1 (during migration): mark the old variant `#[cms(key = "...", deprecated = "Migrate to SiteSlots::NewSlot")]` so `cms_deprecated_slot` flags every remaining call site.
   - Step 2 (once all call sites are migrated): delete the deprecated variant from the enum (and archive its CMS entry) so `lk lint --deny-warnings` passes with **zero** `cms_unused_slot` warnings. Never leave unreferenced variants in final code unless explicitly silenced with `// leptoskit-lint: allow(cms_unused_slot)` during a rollout window.
5. **Use idiomatic LeptosKit builder syntax, supported Tailwind classes, and accessibility.**
   - Write UI trees with `View().class("...").child(...)`, `Heading(1, "...")`, `Text("...")`, PascalCase `#[component]` functions, and `.accessibility_label("...")` on `cms::ImageSlot` / `Image`. Never use `view!` macros in builder projects.
   - Only use Tailwind classes supported by LeptosKit's compiler (unsupported utilities panic at render time): **do NOT use `object-cover` / `object-*`**, and remember `hover:` may only change colors, opacity, and the cursor (never `hover:underline`).
6. **Zero editor Wasm on public pages.**
   - Public pages render `cms::DocumentView`, `cms::Slot`, `cms::ImageSlot`, `cms::Region`, `cms::Zone`, and `cms::RichTextView` via pure SSR/native elements (0 KiB of Canvist editor Wasm). Only the lazy Studio (`[cms].studio_path` or Cloud Console) loads `CanvistEditor` / `CanvistCanvas`.

## Complete `leptoskit.toml` recipes (`[cms]`)

Every table in `leptoskit.toml` uses `deny_unknown_fields`: **never invent keys**.

- Theme tokens live under **`[theme.colors]`** and **`[theme.lengths]`** (NEVER bare `[theme] primary = ...`).
- Do **NOT** invent `[infra]` keys (read `references/cloud-and-infra.md` first, or omit `[infra]` when demonstrating portable `[cms] mode = "auto"`).
- **NEVER write `mount = "/"`**: `mount` is strictly for subpaths like `"/blog"`. For a standalone site on its own host, use **`domain = "blog.example.com"`** (or `subdomain = "blog"` under `[cloud.environments.production]`).

### Recipe A: App + subdomain blog + live-only pricing slot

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
allow_agent_publish = false # keep false so agents create drafts for review unless explicitly asked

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
client_persist = true # local snapshot cache for instant loads on slow/offline connections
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
og_cards = true # auto-renders og:image PNGs via Canvist headless-scene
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
locales = ["en", "fr"]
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

- `cms.mode = "cloud"` **requires** a `[cloud]` table. Prefer `mode = "auto"` so the same config works in `lk dev`, `lk infra`, and LeptosKit Cloud.
- `cms.default_locale` **must** appear in `cms.locales` (lowercase BCP-47 tags only, no duplicates).
- `cms.studio_path` and `cms.sites.<name>.mount` must start with `/`, **cannot be `/`**, cannot have a trailing `/`, and cannot overlap `/pkg`, `/api`, `/live`, `/_leptoskit/services`, or each other.
- Each `[cms.sites.<name>]` must specify **exactly one** of `subdomain`, `domain`, or `mount`.
- Each `[cms.sites.<name>]` cannot specify both `template` and `frontend`; if `frontend` is set, it must exist in `[frontends]`.
- `cms.cache.loading_delay_ms` must be `0..=5000`; `cms.cache.live_only_slots` accepts lowercase slot keys (`pricing.pro-monthly`) or prefix wildcards (`pricing.*`).
- Unknown keys fail validation immediately (`deny_unknown_fields`).

## Idiomatic Rust patterns

### Dynamic sections, images, live-only price, and singleton legal pages

```rust
use leptoskit::prelude::*;
use leptoskit_cms as cms;

#[derive(Clone, Copy, Debug, PartialEq, Eq, cms::Slots)]
pub enum SiteSlots {
	#[cms(key = "about.team-photo", fallback = "/assets/team.webp")]
	AboutTeamPhoto,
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

#[component]
pub fn AboutSection() -> Element {
	View()
		.class("gap-6 p-6")
		.child(cms::Region(SiteSlots::SiteAnnouncement).empty_if_unpublished())
		.child(
			cms::ImageSlot(SiteSlots::AboutTeamPhoto)
				.accessibility_label("Our team in the studio")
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

### Typed blog collection & visual zone

```rust
use leptoskit::prelude::*;
use leptoskit_cms as cms;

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

## Pre-deploy checks & AI agent content workflow

Live today in `lk` (`leptoskit_cli`):

```bash
lk lint --deny-warnings                               # runs cms_no_raw_key, cms_unused_slot, cms_deprecated_slot, cms_missing_fallback + UI/clippy rules
lk cms init                                           # initializes .leptoskit/cms-store.json from [cms]
lk cms audit --deny-warnings                          # validates [cms], typed slot enums, lint rules, and orphaned store keys
lk cms set home.hero "New headline" --draft           # saves a reviewable draft without changing live content
lk cms publish home.hero --review-approved            # promotes draft live (enforces allow_agent_publish & require_review_for)
lk cms rollback home.hero --revision 1                # atomic rollback to an earlier immutable revision
lk cms export --out cms-backup.json                   # portable JSON snapshot (compatible with leptoskit_cms::FileCmsOrigin)
```

Connected developer MCP tools (`lk mcp serve` / `lk mcp http`): `cms_audit`, `cms_list`, `cms_get`, `cms_set_draft`, `cms_publish` (fails closed as an `InReview` draft when `allow_agent_publish = false`), and `cms_rollback`.

Rolling out next with Canvist Studio & LeptosKit Cloud CMS Hub:

- **Humans** collaborate in real time via Canvist CRDT (`canvist_crdt` / `canvist_collab`) inside Cloud Console or `[cms].studio_path` using dedicated `editor` / `author` roles (no `deploy` or secrets access).
- **Hosted remote MCP `2026-07-28`** at `/api/{org}/{project}/{env}/cms-mcp` on Cloud and `/_leptoskit/cms/mcp` self-hosted with scoped tokens (`cms:read`, `cms:draft`, `cms:publish`) and live Cloudflare Cache-Tag purge.
- **Deployment portability:** the exact same `[cms]` config runs on Managed LeptosKit Cloud (`cloud.leptoskit.dev`), Self-Hosted LeptosKit Cloud (`leptoskit_cloud_platform`), one-off Linux servers (`lk infra`), and `lk dev`.
