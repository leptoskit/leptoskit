# leptoskit_web

<!-- {=crateBadges|replace:"CRATE_NAME":"leptoskit_web"} -->

<p align="center">
  <a href="https://crates.io/crates/leptoskit_web"><img alt="crates.io" src="https://img.shields.io/crates/v/leptoskit_web.svg"></a>
  <a href="https://docs.rs/leptoskit_web"><img alt="docs.rs" src="https://docs.rs/leptoskit_web/badge.svg"></a>
  <a href="https://github.com/leptoskit/leptoskit/actions/workflows/ci.yml"><img alt="CI" src="https://github.com/leptoskit/leptoskit/actions/workflows/ci.yml/badge.svg"></a>
  <a href="https://github.com/leptoskit/leptoskit/blob/main/Cargo.toml"><img alt="MSRV" src="https://img.shields.io/badge/MSRV-1.95.0-blue.svg"></a>
  <a href="https://opensource.org/license/unlicense"><img alt="License: Unlicense" src="https://img.shields.io/badge/license-Unlicense-blue.svg"></a>
</p>

<!-- {/crateBadges} -->

<!-- {=webSummary} -->

Fine-grained, zero-Tachys web runtime for leptoskit: direct keyed DOM renderer for `leptoskit_native::Element` trees, fast single-buffer and async SSR with `SuspenseContext` and `MetaContext`, single-pass hydration, partial-hydration islands, lightweight HTML builders, direct Axum SSR routes, and zero-PII flight-recorder breadcrumbs.

<!-- {/webSummary} -->

## Highlights

- **Direct DOM renderer & keyed reconciler** for `leptoskit_native::Element` trees (`mount_to_body`, `screen`), patching only changed text, attributes, styles, and keyed children while preserving input focus and memoized subtrees.
- **Fast single-buffer SSR & Async SSR** (`render_element_to_string`, `render_to_string`, `render_document_async`) with `MemorySharedContext` dehydration, `SuspenseContext` settlement, `MetaContext` `<head>` management, deduplicated scoped CSS, and XSS-safe JSON/HTML escaping with optional CSP nonces.
- **Single-pass pre-order hydrator & partial-hydration islands** (`hydrate_body`, `hydrate_islands`, `register_island`) backed directly by `leptoskit_reactive`.
- **Direct Axum SSR integration** (`LeptoskitRoutes`, `render_app_async`, `render_app_async_with_context`, `ResponseOptions`, `redirect`).
- **Built-in observability**: every DOM commit, hydration pass, and hydration mismatch records zero-PII breadcrumbs in `leptoskit_reactive::flight_recorder`.
