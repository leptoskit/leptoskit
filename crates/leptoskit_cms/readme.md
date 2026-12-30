# `leptoskit_cms`

Instant-first, type-safe CMS runtime for LeptosKit applications.

## Highlights

- **Zero magic strings:** declare CMS slots on Rust enums via `#[derive(cms::Slots)]`, documents via `#[derive(cms::Document)]`, and collections via `#[derive(cms::Collection)]`.
- **Instant-first multi-tier cache:** L0 zero-copy `Arc` memory snapshots + L1 `leptoskit_wire` (LKW v1 + LZ4) persistent snapshots serve cached content immediately (`< 1 ms`) even on terrible or offline connections while refreshing silently in the background via singleflight coalescing.
- **Strict `live-only` (`no-stale`) freshness:** live prices, inventory counts, and other real-time slots bypass L1 persistence and stale caches completely, pairing with anti-flash `DelayedLoading` and explicit `.unavailable(...)` handlers.
- **Canvist-compatible rich text & canvas scenes:** pure Rust structured content rendered directly to `leptoskit_native::Element` trees with strict URL sanitization and zero editor Wasm on public pages.
- **Workflow & site publishing:** draft review gates (`require_review_for`, `allow_agent_publish = false`), immutable revisions with instant rollback, multi-locale fallback, slug redirect flattening/cycle detection, and RSS/sitemap/`llms.txt` generators.
