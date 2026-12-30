---
leptoskit: minor
leptoskit_axum: minor
leptoskit_web: patch
leptoskit_cli: patch
---

# Default Axum compression, smart static caching, and web SSR

Turns on dynamic Brotli/Gzip compression and tuned HTTP/2 windows by default for Axum servers, upgrades static and SPA caching, shrinks SSR HTML/CSS/hydration payloads, adds LIS keyed DOM reconciliation, and re-exports `leptoskit::wire`:

- **`leptoskit_axum`**: Auto-mounts `compression_layer()` in `serve_listener_with` (skipping `1xx`/`204`/`304`, `Content-Digest`, and already-compressed responses), configures 2 MiB stream / 4 MiB connection / 64 KiB frame HTTP/2 windows, adds `is_content_hashed_asset` + `StaticCacheControl` (`immutable` for hashed assets, `must-revalidate` for unhashed assets), and upgrades `SpaFallback` to async cached `index.html` + `.br`/`.gz` serving with weak `ETag`, `304`, and `HEAD` body suppression.
- **`leptoskit_web`**: Embeds non-string JSON hydration payloads directly without double-encoding/`\"` escaping (with backward-compatible zero-dependency parsing in `dom.rs`), omits duplicate inline Tailwind CSS on SSR when `static_tailwind` is enabled, deduplicates multi-native stylesheets, trims CSS `f32` precision noise to 4 decimal places, caches release `theme_head` reads via `OnceLock`, uses `O(N log N)` LIS keyed list reconciliation, and batches overlay layout reads/writes with rAF-throttled scroll teardown.
- **`leptoskit` and `leptoskit_cli`**: Re-exports `leptoskit_wire` as `leptoskit::wire` (`wire` and `rpc` features), routes `leptoskit serve` proxies through `leptoskit_axum::serve_listener`, and applies `CARGO_PROFILE_RELEASE_PANIC=abort` and `CARGO_PROFILE_RELEASE_STRIP=symbols` (preserving build-override strip safety) on default release Wasm builds.
