# `leptoskit_cms_macros`

Procedural derive macros for typed LeptosKit CMS schemas:

- `#[derive(cms::Slots)]` — compile-time-checked slot key enums with per-slot freshness (`stale-while-revalidate`, `max-stale`, `live-only`, `immutable`), fallback metadata, and deprecation tracking.
- `#[derive(cms::Document)]` — singleton document metadata (such as Privacy Policy or Terms of Use).
- `#[derive(cms::Collection)]` — typed content collections (such as blog posts and authors).

Use through `leptoskit_cms` (`use leptoskit_cms as cms;`).
