---
"leptoskit_native": minor
---

# Add CMS runtime crate and anti-flash DelayedLoading

Adds `LoadingState` and `DelayedLoading` (pure `@starting-style` + `delay-*` anti-flash loading wrapper, default `200 ms`) beside `Skeleton` in `leptoskit_native::components`.

Adds the workspace `leptoskit_cms` and `leptoskit_cms_macros` crates (`#[derive(Slots)]`, `#[derive(Document)]`, `#[derive(Collection)]`, instant-first L0/L1/L2 `CmsClient` with LKW v1 + LZ4 persistent snapshots, singleflight coalescing, strict `LiveOnly` zero-stale enforcement, Canvist-compatible `RichTextView`, editorial review gates, rollback, redirects, and site feeds).
