# LeptosKit CMS

Engineering contract for database-backed dynamic content across LeptosKit and LeptosKit Cloud. Follows the same design discipline as [LeptosKit Cloud](cloud.md), [Hosted notifications](cloud-notifications.md), and [Test & Seeding MCP](cloud-test-mcp.md).

## 1. Goal and principles

Applications frequently need non-engineers and AI agents to update parts of a live site — Privacy Policy, Terms of Use, About Us copy, hero banners, images, landing sections, and blog posts — **without going through a code release**, while keeping compile-time Rust safety, real-time collaborative editing via **Canvist**, and zero vendor lock-in across all three deployment tracks:

1. **Managed LeptosKit Cloud (`cloud.leptoskit.dev`):** zero-ops cluster CMS Hub (`leptoskit-cloud-cms`) with isolated per-environment Postgres (`cms_<env>`), S3/R2/B2 media prefixes, Canvist CRDT sync rooms, Cloudflare Cache-Tag purge, Cloud Console Studio, and hosted MCP `2026-07-28`.
2. **Self-hosted LeptosKit Cloud (`lk cloud self-host init|up`):** identical hub and control plane deployed onto operator-owned infrastructure via `leptoskit_cloud_platform`.
3. **One-off self-hosted infrastructure (`lk infra init|up`) & local development (`lk dev`):** embedded in-process mount or `[services.cms]` sidecar on SQLite/Postgres with local disk or S3 media.

Core invariants:

- **Zero magic strings:** every CMS slot, image slot, region, and visual zone is addressed through a Rust enum deriving `cms::Slots` (`CmsSlotKey`), never bare string literals. `leptoskit_lint` enforces key hygiene, cross-file unused-slot detection, deprecation warnings, and fallback presence **before deployment**.
- **Draft CRDT vs. immutable published snapshots:** editors and AI agents edit live Canvist CRDT (`CollabRoom` / `CVDL` / `CVSN`) draft rooms concurrently; the live site reads only immutable published snapshots (`entry_revisions`) and falls back to compiled defaults if unpublished.
- **Zero editor Wasm on public reads:** public readers receive pure SSR HTML / minimal islands with 0 KiB of Canvist editor Wasm. Only signed-in editors load the lazy `leptoskit_cms_studio` bundle.
- **Cross-platform delivery:** Canvist rich-text ASTs and registered `#[derive(cms::Block)]` sections render to DOM on web and to real native widgets on iOS, Android, macOS, Windows, Linux, and TUI.

## 2. Crate topology

One-way dependency rule (matching [cloud.md §2](cloud.md#2-crates)): published core crates never depend on unpublished CMS/Canvist crates or cloud crates.

| Crate                                | Published      | Responsibility                                                                                                                                                                                                                                                                                                                    |
| ------------------------------------ | -------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `crates/leptoskit_config/src/cms.rs` | yes            | `[cms]` table, `[cms.sites.<name>]`, workflow/media/cache/environment validation, JSON Schema                                                                                                                                                                                                                                     |
| `crates/leptoskit_lint/src/cms.rs`   | yes            | Four static CMS rules (`cms_no_raw_key`, `cms_unused_slot`, `cms_deprecated_slot`, `cms_missing_fallback`), cross-file slot tracking, and `discover_cms_slots` inventory                                                                                                                                                          |
| `crates/leptoskit_cli`               | yes            | `lk cms` (21 subcommands), 12 `lk mcp` CMS tools, `lk cloud self-host init\|up`, `lk cloud launch --template`, `lk cloud eject`, `lk infra init\|up`, `lk new --template`                                                                                                                                                         |
| `crates/leptoskit_cloud`             | yes            | `Permission::{CmsRead, CmsDraft, CmsPublish, CmsManage}`, `TokenScope::{CmsRead, CmsDraft, CmsPublish}` (`cms_read`, `cms_draft`, `cms_publish`), `HostedService::Cms`, wasm32-clean `cms` contract (`EditorialRole`, `CmsQuotaLimits`, `_leptoskit-zone.<apex>` subdomain verification, `OfficialTemplateImage`)                 |
| `crates/leptoskit_canvist`           | built (unpub.) | `CollabRoom` CRDT (`CVDL`/`CVSN`, `DecodeLimits::relay_default()`, presence, anchored comments), `CanvasArtboard` / `CanvistCanvasState` (`render_svg`, `1200×630` `render_og_png`), and `StarterKit` `RichDocument` / `Extensions::rich_text()`                                                                                  |
| `crates/leptoskit_cms`               | built (unpub.) | Core runtime (`CmsSlotKey`, `RichText`, `CanvasScene`, `BlockRegistry`/`Zone`, `ReleaseManager`, `PreviewSigner`, `CmsSearchIndex`, `MediaPipeline`, `RedirectTable`, RSS/Sitemap/`llms.txt`), L0/L1 LKW+LZ4 SWR cache, strict `LiveOnly`, singleflight, zero-editor-Wasm views, optional `server` Axum + MCP router, `cms_bench` |
| `crates/leptoskit_cms_macros`        | built (unpub.) | `#[derive(cms::Slots)]`, `#[derive(cms::Document)]`, `#[derive(cms::Collection)]`, and `#[derive(cms::Block)]` with compile-time duplicate-key checks                                                                                                                                                                             |
| `crates/leptoskit_cms_studio`        | built (unpub.) | Lazy-loaded Studio (`StudioState` + pure builder views for Documents, Slots, Visual Builder, Content Releases, Media, and Redirects; zero dependency from `leptoskit_cms`)                                                                                                                                                        |
| `crates/leptoskit_cms_templates`     | built (unpub.) | Five official templates (`blog`, `docs`, `changelog`, `landing`, `portfolio`), `[cms.sites.<name>]` host/path router, canonical SEO/`hreflang`/`noindex`, RSS/Atom/JSON Feed/`sitemap.xml`/`llms.txt`, Canvist OG PNG cards, and `eject_template_files`                                                                           |
| `crates/leptoskit_cloud_cms`         | built (no)     | Multi-tenant cluster CMS Hub (`leptoskit-cloud-cms`), `/t/{tenant_hex}/_leptoskit/cms/{*rest}`, always-live `/export`, `/api/{org}/{project}/{env}/cms-mcp`, environment bindings (`MirrorProduction`/`ForkProduction`/`Isolated` + `promote`), spend-cap `402` write pause, `CachePurger`                                        |

## 3. Configuration contract (`[cms]`)

Implemented in `crates/leptoskit_config/src/cms.rs` and exported to `docs/src/schemas/leptoskit.v0.schema.json`:

```toml
[cms]
enabled = true
mode = "auto" # "auto" | "embedded" | "service" | "cloud"
studio_enabled = true
studio_path = "/_leptoskit/cms"
locales = ["en", "fr"]
default_locale = "en"
strict_keys = true

[cms.workflow]
require_review_for = ["privacy-policy", "terms-of-use"]
allow_agent_publish = false

[cms.media]
bucket = "cms-media"
max_upload_mb = 25
formats = ["avif", "webp"]
strip_exif = true

[cms.cache]
default_freshness = "stale-while-revalidate" # "stale-while-revalidate" | "max-stale" | "live-only" | "immutable"
s_maxage_seconds = 3600
stale_while_revalidate_seconds = 86400
edge_purge = true
client_persist = true
loading_delay_ms = 200
live_only_slots = ["pricing.*"]

[cms.environments]
preview = "mirror-production" # "mirror-production" | "fork-production" | "isolated"
staging = "fork-production"

[cms.sites.blog]
subdomain = "blog" # mutually exclusive with `domain` and `mount`
template = "blog" # mutually exclusive with `frontend`
collections = ["posts", "authors"]
theme = "inherit" # "inherit" | "custom"
og_cards = true
rss = true
sitemap = true
llms_txt = true
```

Validation invariants:

- `mode = "cloud"` requires `[cloud]`.
- `locales` is non-empty, contains valid lowercase BCP-47 tags without duplicates, and includes `default_locale`.
- `studio_path` and site `mount` prefixes start with `/`, are not `/`, have no trailing `/`, and never overlap `/pkg`, `/api`, `/live`, `/_leptoskit/services`, or each other.
- Each `[cms.sites.<name>]` sets **exactly one** placement (`subdomain`, `domain`, or `mount`), never sets both `template` and `frontend`, validates `frontend` against `[frontends]`, and validates `template` against built-ins (`blog`, `docs`, `changelog`, `landing`, `portfolio`) or `https://` URLs.
- `cache.loading_delay_ms` is `0..=5000`; `cache.live_only_slots` accepts lowercase slot keys or `prefix.*` wildcards.
- Setting `[cms]` with `strict_keys = true` (the default) automatically raises `cms_no_raw_key` to `deny` in `leptoskit_lint` unless `[lint.rules].cms_no_raw_key` overrides it explicitly.

## 4. Type-safe slot enums and static lint rules

Every CMS slot key is declared once on a Rust enum:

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
	#[cms(key = "home.old-banner", deprecated = "Migrate to SiteSlots::SiteAnnouncement")]
	HomeOldBanner,
}
```

Four rules in `crates/leptoskit_lint/src/cms.rs` check source before any build or deploy:

| Rule                   | Default | Elevated by `[cms] strict_keys = true` | What it checks                                                                                                                                     |
| ---------------------- | ------- | -------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------- |
| `cms_no_raw_key`       | `warn`  | `deny`                                 | Rejects raw string literals passed to `cms::Slot`, `cms::ImageSlot`, `cms::Region`, `cms::Zone`, or `Cms*` aliases                                 |
| `cms_unused_slot`      | `warn`  | `warn`                                 | Cross-file project-scoped check flagging `#[derive(cms::Slots)]` variants never referenced anywhere in source                                      |
| `cms_deprecated_slot`  | `warn`  | `warn`                                 | Flags every call site referencing a variant annotated with `#[cms(deprecated = "...")]` or `#[deprecated]`                                         |
| `cms_missing_fallback` | `warn`  | `warn`                                 | Requires `.fallback(...)`, `.empty_if_unpublished()`, `#[cms(fallback = "...")]`, or (for `live-only` slots) `.unavailable(...)` / `.pending(...)` |

## 5. Collaboration, editorial RBAC, and agent-first MCP

- **Canvist CRDT:** drafts persist as `CollabRoom` `CVDL` deltas compacted to `CVSN` snapshots with `DecodeLimits::relay_default()`. Both humans in Studio and AI agents via MCP/CLI patch drafts as CRDT operations so concurrent edits converge deterministically without clobbering.
- **Editorial roles & token scopes:** dedicated non-developer `EditorialRole::{Editor, Author, Viewer}` plus scoped Cloud tokens (`cms_read`, `cms_draft`, `cms_publish` in `leptoskit_cloud::access::TokenScope`, enforced by the 36-caller CMS authorization matrix test) keep content writers and agents strictly isolated from `deploy`, `secrets`, `publish`, and billing mutations.
- **MCP `2026-07-28`:** hosted over Streamable HTTP at `/api/{org}/{project}/{env}/cms-mcp` on Cloud and `/_leptoskit/cms/mcp` self-hosted, plus 12 local developer tools on `lk mcp serve` / `lk mcp http` (`cms_audit`, `cms_list`, `cms_get`, `cms_set_draft`, `cms_publish`, `cms_rollback`, `cms_search`, `cms_diff`, `cms_history`, `cms_create_preview_url`, `cms_release_publish`, `cms_redirect_add`).

## 6. Security and edge-case invariants

1. **Schema compatibility:** stored entries record `schema_version`; decoders preserve unknown fields; unrecognized rich-text/block types degrade safely; `lk cms schema check` and `lk cms audit` flag breaking removals and orphaned published store entries before deploy.
2. **Draft preview isolation:** HMAC-SHA256 signed preview URLs (`PreviewSigner` / `lk cms preview`) mint an `HttpOnly`, `SameSite=Lax` cookie forcing `Cache-Control: private, no-store`, `X-Robots-Tag: noindex, nofollow`, and CDN cache bypass.
3. **Cache invalidation:** published SSR responses emit deterministic `Cache-Tag` headers (`cms:env:<id>`, `cms:entry:<id>`, `cms:col:<name>`, `cms:slot:<key>`) purged via `CachePurger` on publish/rollback.
4. **XSS & media hardening:** Canvist ASTs never emit raw HTML; links allowlist `https:`, `http:`, `mailto:`, and relative `/`; embedded sections come strictly from compiled Rust `BlockRegistry` allowlists; uploaded media checks magic bytes, strips EXIF, rejects `image/svg+xml` XSS payloads, serves with `X-Content-Type-Options: nosniff` + `Content-Security-Policy: default-src 'none'; sandbox`, and uses revision-safe reference-counted GC.
5. **Redirects & canonical SEO:** renaming a published slug writes a `301` redirect with chain flattening and cycle rejection; primary custom domains drive `<link rel="canonical">`, `hreflang`, `sitemap.xml`, and RSS while `*.leptoskit.app` emits `X-Robots-Tag: noindex`.
6. **Spend-cap resilience & zero lock-in:** exceeding a Cloud spend cap pauses CMS writes (`402 Payment Required`) while public reads and `/export` stay live; `lk cms export` / `lk cms import` / `lk cms promote` move content losslessly across Cloud, self-hosted Cloud, and `lk infra`.

## 7. As built

- **Slice A (PR #1918):** `[cms]` config schema & validation (`crates/leptoskit_config/src/cms.rs`), 4 JSON schema aliases, 4 static CMS rules in `leptoskit_lint`, initial docs & embedded skill.
- **Slice B (PR #1921):** `LoadingState` & anti-flash `DelayedLoading` in `leptoskit_native`; `leptoskit_cms_macros` (`Slots`, `Document`, `Collection`); `leptoskit_cms` L0/L1 LKW+LZ4 SWR cache, strict `LiveOnly`, singleflight, `MemoryCmsOrigin`/`FileCmsOrigin`/`SimulatedNetworkOrigin`, `RedirectTable`, RSS/Sitemap/`llms.txt`, and zero-editor-Wasm views.
- **Slice C (PR #1922 & expanded in PR 10):** fast-lane `cms_bench` covering L0 lookup throughput, < 5 ms SWR TTFV under 2,000 ms latency, L1 LKW+LZ4 byte budgets, 50-slot page assembly, 64-way singleflight, Canvist CRDT 3-peer merge + `DecodeLimits`, TF-IDF search, atomic 20-entry Content Release publish/rollback, Canvist `1200×630` OpenGraph PNG/SVG rendering, and 0-failure correctness gates.
- **Slice D (PR #1924):** `leptoskit_lint::discover_cms_slots` inventory, initial `lk cms` CLI, and first 6 `lk mcp` CMS tools.
- **Slice E (PR #1928):** `leptoskit_canvist` (`CollabRoom` CRDT, `CanvasArtboard` SVG/PNG, `StarterKit` `RichDocument`) and `leptoskit_cms` (`#[derive(cms::Block)]`, `BlockRegistry`/`Zone`, `ReleaseManager`, `PreviewSigner`, `CmsSearchIndex`, `MediaPipeline`, optional `server` Axum + MCP `2026-07-28` router).
- **Slice F (PR #1930):** `leptoskit_cms_studio` lazy-loaded 6-tab Studio state and pure builder UI.
- **Slice G (PR #1931):** `leptoskit_cms_templates` 5 official templates (`blog`, `docs`, `changelog`, `landing`, `portfolio`), site routing, SEO/feeds/OG cards, and `eject_template_files`.
- **Slice H (PR #1934):** `leptoskit_cloud` CMS permissions/scopes (`cms_read`, `cms_draft`, `cms_publish`) + wasm32 `cms` contract + 36-caller authorization matrix test, and `leptoskit_cloud_cms` multi-tenant cluster CMS Hub (`leptoskit-cloud-cms`).
- **Slice I (PR #1935):** expanded `lk cms` (21 subcommands), 12 `lk mcp` CMS tools, `lk cloud self-host init|up`, `lk cloud launch --template`, `lk cloud eject`, `lk infra init|up`, and `lk new --template`.

### Remaining maintainer step

- Crates.io placeholder publish and GitHub Actions trusted publisher enrollment for `leptoskit_canvist`, `leptoskit_cms`, `leptoskit_cms_macros`, `leptoskit_cms_studio`, and `leptoskit_cms_templates` before flipping `publish = false` (maintainer local step with crates.io credentials; `leptoskit_cloud_cms` stays `publish = false` as an internal cluster hub binary alongside `leptoskit_cloud_notifications`).
