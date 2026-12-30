# LeptosKit CMS

Engineering contract for database-backed dynamic content across LeptosKit and LeptosKit Cloud. Follows the same design discipline as [LeptosKit Cloud](cloud.md), [Hosted notifications](cloud-notifications.md), and [Test & Seeding MCP](cloud-test-mcp.md).

## 1. Goal and principles

Applications frequently need non-engineers and AI agents to update parts of a live site — Privacy Policy, Terms of Use, About Us copy, hero banners, images, landing sections, and blog posts — **without going through a code release**, while keeping compile-time Rust safety, real-time collaborative editing via **Canvist**, and zero vendor lock-in across all three deployment tracks:

1. **Managed LeptosKit Cloud (`cloud.leptoskit.dev`):** zero-ops cluster CMS Hub (`leptoskit-cloud-cms`) with isolated per-environment Postgres (`cms_<env>`), S3/R2/B2 media prefixes, Canvist CRDT sync rooms, Cloudflare Cache-Tag purge, Cloud Console Studio, and hosted MCP `2026-07-28`.
2. **Self-hosted LeptosKit Cloud (`lk cloud self-host`):** identical hub and control plane deployed onto operator-owned infrastructure via `leptoskit_cloud_platform`.
3. **One-off self-hosted infrastructure (`lk infra`) & local development (`lk dev`):** embedded in-process mount or `[services.cms]` sidecar on SQLite/Postgres with local disk or S3 media.

Core invariants:

- **Zero magic strings:** every CMS slot, image slot, region, and visual zone is addressed through a Rust enum deriving `cms::Slots` (`CmsSlotKey`), never bare string literals. `leptoskit_lint` enforces key hygiene, cross-file unused-slot detection, deprecation warnings, and fallback presence **before deployment**.
- **Draft CRDT vs. immutable published snapshots:** editors and AI agents edit live `canvist_crdt` draft rooms concurrently; the live site reads only immutable published snapshots (`entry_revisions`) and falls back to compiled defaults if unpublished.
- **Zero editor Wasm on public reads:** public readers receive pure SSR HTML / minimal islands with 0 KiB of Canvist editor Wasm. Only signed-in editors load the lazy `leptoskit_cms_studio` bundle.
- **Cross-platform delivery:** Canvist rich-text ASTs and registered `#[derive(cms::Block)]` sections render to DOM on web and to real native widgets on iOS, Android, macOS, Windows, Linux, and TUI.

## 2. Crate topology

One-way dependency rule (matching [cloud.md §2](cloud.md#2-crates)): core crates never depend on cloud crates.

| Crate                                | Published      | Responsibility                                                                                                                                                                                                                                                   |
| ------------------------------------ | -------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `crates/leptoskit_config/src/cms.rs` | yes            | `[cms]` table, `[cms.sites.<name>]`, workflow/media/cache/environment validation, JSON Schema                                                                                                                                                                    |
| `crates/leptoskit_lint/src/cms.rs`   | yes            | Four static CMS rules (`cms_no_raw_key`, `cms_unused_slot`, `cms_deprecated_slot`, `cms_missing_fallback`), cross-file slot tracking, and `discover_cms_slots` inventory                                                                                         |
| `crates/leptoskit_cli/src/cms.rs`    | yes            | `lk cms` CLI (`init`, `audit`, `list`, `get`, `set`, `publish`, `rollback`, `export`, `import`) and `mcp/cms.rs` developer MCP tools (`cms_audit`, `cms_list`, `cms_get`, `cms_set_draft`, `cms_publish`, `cms_rollback`)                                        |
| `crates/leptoskit_cms`               | built (unpub.) | Shared types (`CmsSlotKey`, `RichText`, `CanvasScene`, `MediaRef`, `RedirectTable`, RSS/Sitemap/`llms.txt`), instant SWR L0/L1 LKW+LZ4 cache, strict `LiveOnly` policy, singleflight, `MemoryCmsOrigin`/`FileCmsOrigin`, zero-editor-Wasm views, and `cms_bench` |
| `crates/leptoskit_cms_macros`        | built (unpub.) | `#[derive(cms::Slots)]`, `#[derive(cms::Document)]`, `#[derive(cms::Collection)]` with compile-time duplicate-key checks                                                                                                                                         |
| `crates/leptoskit_cms_studio`        | planned        | Lazy-loaded Wasm Studio (`CanvistEditor`, `CanvistCanvas`, click-to-edit visual overlay, Content Releases, media library, Workings drawer)                                                                                                                       |
| `crates/leptoskit_cms_templates`     | planned        | Built-in `blog`, `docs`, `changelog`, `landing`, and `portfolio` templates (RSS, Atom, Sitemap, `llms.txt`, Canvist `headless-scene` OG cards)                                                                                                                   |
| `crates/leptoskit_cloud_cms`         | planned (no)   | Cluster hub binary (`leptoskit-cloud-cms`, worker role `cms`) following `leptoskit_cloud_notifications`                                                                                                                                                          |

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

- **Canvist CRDT:** drafts persist as `canvist_crdt` binary deltas (`CVDL`) compacted to columnar snapshots (`CVSN`), synced via `canvist_collab::SyncSession`. Both humans in Canvist Studio and AI agents via MCP/CLI patch drafts as CRDT operations so concurrent edits merge cleanly.
- **Editorial roles & token scopes:** dedicated non-developer `editor` and `author` roles plus scoped Cloud tokens (`cms:read`, `cms:draft`, `cms:publish`, optionally collection-scoped) keep content writers and agents strictly isolated from `deploy`, `secrets`, and infrastructure mutations.
- **MCP `2026-07-28`:** hosted at `/api/{org}/{project}/{env}/cms-mcp` on Cloud and `/_leptoskit/cms/mcp` self-hosted, exposing `cms://schema`, `cms://entry/{type}/{slug}`, `cms_list_entries`, `cms_search`, `cms_upsert_draft`, `cms_update_slot`, `cms_upload_media`, `cms_create_preview_url`, `cms_diff`, `cms_publish`, `cms_schedule`, `cms_rollback`, and `ui://cms/preview-card`. Production publishes respect `[cms.workflow]` and trigger `leptoskit_mcp` MRTR confirmation (`elicitation`) when human review is required.

## 6. Security and edge-case invariants

1. **Schema compatibility:** stored entries record `schema_version`; decoders preserve unknown fields; `canvist_crdt` hides unrecognized block types without corruption; `lk cms schema check` flags breaking removals and orphaned published DB entries before deploy.
2. **Draft preview isolation:** signed single-use preview tokens mint an `HttpOnly`, `SameSite=Lax` cookie forcing `Cache-Control: private, no-store`, `X-Robots-Tag: noindex, nofollow`, and CDN cache bypass.
3. **Cache invalidation:** published SSR responses emit deterministic `Cache-Tag` headers (`cms:env:<id>`, `cms:entry:<id>`, `cms:col:<name>`, `cms:slot:<key>`) purged via internal live channel + Cloudflare Cache-Tag purge on publish.
4. **XSS & media hardening:** Canvist ASTs never emit raw HTML; links allowlist `https:`, `http:`, `mailto:`, and relative `/`; embedded widgets come strictly from compiled Rust allowlists (`ComponentRegistry` / `AgentUi`); uploaded media checks magic bytes, strips EXIF, serves with `X-Content-Type-Options: nosniff` + `Content-Security-Policy: default-src 'none'; sandbox`, and uses revision-safe reference-counted GC.
5. **Redirects & canonical SEO:** renaming a published slug writes a `301` redirect with chain flattening and cycle rejection; primary custom domains drive `<link rel="canonical">`, `sitemap.xml`, and RSS while `*.leptoskit.app` emits `X-Robots-Tag: noindex`.
6. **Zero lock-in:** `lk cms export` / `lk cms import` round-trips Markdown, Canvist JSON, schemas, redirects, and media between Cloud and self-hosted deployments.

## 7. As built

### Slice A: Configuration, JSON Schema, static lint rules, docs & agent skill (built)

- `crates/leptoskit_config/src/cms.rs`: complete `[cms]` schema, validation, and JSON Schema generation across all four published schema aliases (`docs/src/schema.json`, `docs/src/schemas/leptoskit.schema.json`, `docs/src/schemas/leptoskit.v0.schema.json`).
- `crates/leptoskit_config/src/application.rs`: `lint_config` automatically elevates `cms_no_raw_key` to `deny` when `[cms]` is enabled with `strict_keys = true` unless explicitly overridden in `[lint.rules]`.
- `crates/leptoskit_lint/src/cms.rs`: `cms_no_raw_key`, cross-file `cms_unused_slot`, `cms_deprecated_slot`, and `cms_missing_fallback` wired into `walk.rs`, `check.rs`, and `rules.rs`.
- Public guide (`docs/src/guide/48-cms.md`), configuration reference (`docs/src/guide/03-configuration.md`), linting guide (`docs/src/guide/23-linting.md`), and embedded agent skill (`skills/leptoskit/references/cms-and-content.md` synced to `crates/leptoskit_cli/skill/`).

### Slice B: Core runtime, derive macros, instant SWR cache, and `DelayedLoading` (built)

- `crates/leptoskit_native/src/components/kit.rs`: added `DEFAULT_LOADING_DELAY_MS`, `LoadingState(label)`, and zero-JS anti-flash `DelayedLoading(delay_ms, child)` beside `Skeleton`/`SkeletonCircle`/`SkeletonText`.
- `crates/leptoskit_cms_macros` (`publish = false`): `#[derive(cms::Slots)]`, `#[derive(cms::Document)]`, and `#[derive(cms::Collection)]` with compile-time duplicate key checks and per-variant freshness/fallback/deprecation metadata.
- `crates/leptoskit_cms` (`publish = false`): L0 zero-copy `Arc` cache + L1 `leptoskit_wire` (LKW v1 + LZ4) persistent snapshots, singleflight stampede coalescing, ETag `304 Not Modified`, push invalidation, structural zero-stale enforcement for `FreshnessPolicy::LiveOnly`, `MemoryCmsOrigin` / `FileCmsOrigin` / `SimulatedNetworkOrigin`, redirect chain flattening + cycle rejection, RSS/Sitemap/`llms.txt` builders, and zero-editor-Wasm builder components (`RichTextView`, `Slot`, `ImageSlot`, `Region`, `DocumentView`) with strict XSS URL allowlisting.

### Slice C: Fast-lane CMS benchmarks and CI performance gates (built)

- `crates/leptoskit_cms/examples/cms_bench.rs`, `benchmarks/scripts/cms_bench.ts`, `benchmarks/scripts/perf_comment.ts`, `benchmarks/tests/perf_reporting.test.ts`, and `.github/workflows/performance.yml`: locks in sub-microsecond L0 lookup throughput, < 5 ms SWR Time-To-First-Visible under a simulated 2,000 ms terrible network, L1 LKW+LZ4 snapshot byte budgets (~14.5× smaller than JSON), 50-slot + Canvist `RichTextView` page assembly, 64-way singleflight coalescing, and hard `0`-failure correctness gates.

### Slice D: `lk cms` CLI, developer MCP tools, and slot inventory (built)

- `crates/leptoskit_lint`: exported `CmsSlotInventory` and `discover_cms_slots` for cross-file typed-slot discovery.
- `crates/leptoskit_cli/src/cms.rs`: added `lk cms` (`init`, `audit`, `list`, `get`, `set`, `publish`, `rollback`, `export`, `import`) operating on the exact `FileCmsOrigin` JSON store schema (`.leptoskit/cms-store.json`) with workflow gates (`allow_agent_publish`, `require_review_for`) and orphaned store-key detection.
- `crates/leptoskit_cli/src/mcp/cms.rs`: added six developer MCP tools (`cms_audit`, `cms_list`, `cms_get`, `cms_set_draft`, `cms_publish`, `cms_rollback`) wired into `lk mcp serve` and `lk mcp http`.

### Not yet built

- Crates.io placeholder publish and trusted publisher enrollment for `leptoskit_canvist`, `leptoskit_cms`, and `leptoskit_cms_macros` (maintainer local step).
- `leptoskit_canvist` StarterKit formatting, `canvist_collab` sync binding, and `CanvistCanvas(id)`.
- `leptoskit_cms_studio` lazy Wasm Studio and visual editing bridge.
- `leptoskit_cloud_cms` cluster hub, hosted `cms-mcp` endpoints, editorial roles, and Cloud Console CMS tab.
- `leptoskit_cms_templates`, `Source::Template` zero-compile launch, and `[cms.sites.<name>]` runtime routing.
- `lk cloud self-host init|up` and `lk infra init|up` wrappers.
