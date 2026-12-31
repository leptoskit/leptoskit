# `leptoskit_cms_studio`

Lazy-loaded LeptosKit CMS Studio UI built with pure LeptosKit builder components (`View`, `Text`, `Heading`, `Button`, `Image`) and `leptoskit_canvist`.

Public reader pages never import this crate, keeping public Wasm bundles at **0 KiB** of editor or Studio overhead. It loads on demand on `/_leptoskit/cms` (self-hosted / `lk dev`) and inside the LeptosKit Cloud Console.

## Surfaces

- **Content & Canvist Editor:**
  - collection/slot browser
  - locale health & stale-translation indicators
  - live collaborative presence cursors (human editors + AI agents)
  - anchored inline comments
- **Visual Zone Builder:**
  - allowlisted `#[derive(cms::Block)]` palette
  - drag-and-drop block reordering
  - visibility toggles
  - prop inspector
  - preview-only click-to-edit `data-lk-cms-path` source-map resolution
- **Canvist Canvas Designer:** `1200×630` `OpenGraph` social card template inspector with `{{binding}}` substitution and live SVG/PNG preview metadata.
- **Media Library:** focal-point and accessible alt-text editor with revision-safe reference counts.
- **Releases & Rollback:**
  - atomic multi-entry Content Release bundle diff
  - UTC schedule inspection
  - one-click revision rollback
- **Workings Drawer:** shows
  - the underlying Rust slot key/enum
  - effective freshness policy (`StaleWhileRevalidate` / `LiveOnly`)
  - `Cache-Control` & `Cache-Tag` headers
  - CRDT vector clock
  - copyable `lk cms` + MCP commands
