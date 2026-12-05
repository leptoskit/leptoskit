---
"leptoskit_native": minor
"leptoskit_web": minor
"leptoskit": minor
"leptoskit_tui": minor
"leptoskit_gtk": patch
"leptoskit_appkit": patch
"leptoskit_uikit": patch
"leptoskit_windows": patch
"leptoskit_android": patch
"leptoskit_bridge_ffi": patch
"leptoskit_watch": patch
---

# Add RichText sanitized HTML and Link target/rel support

Resolves #766 and #767:

- `RichText(html)` / `SanitizedHtml(html)` (`NativeKind::RichText`, wire code 32): sanitizes HTML fragments via a built-in allow-list sanitizer (stripping `<script>`, `<iframe>`, `on*` handlers, and unsafe URLs), renders sanitized HTML on web SSR & CSR, and automatically extracts clean, entity-decoded plain text on native desktop, mobile, and terminal backends.
- Link `target` & `rel`: adds `Element::rel(...)`, `Element::target_name(...)`, `LinkTarget::{Parent, Top}`, and ergonomic `Link(label, href)` while always preserving `noopener noreferrer` on `target="_blank"` anchors.
