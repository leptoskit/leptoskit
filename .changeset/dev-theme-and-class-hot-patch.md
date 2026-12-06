---
leptoskit_cli: minor
---

# Subsecond theme and `.class(...)` hot-patching in dev

`leptoskit dev` now skips Cargo entirely when only `[theme]` changes in
`leptoskit.toml`, refreshing web theme and font stylesheets in milliseconds.
For `.rs` edits that change only string literals inside `.class("...")` calls,
the dev loop verifies the edit with `syn`, compiles the updated Tailwind CSS
directly into `dist/_leptoskit/hot-patch.css` and `hot-patch.json` in
subsecond time, and falls back cleanly on structural Rust edits.
