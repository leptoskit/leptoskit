---
leptoskit_bridge_ffi: minor
leptoskit_cli: minor
leptoskit_native: minor
---

# Auto-install [theme] tokens across web and native hosts

- Add a process-wide fallback store and `Theme::install_global_json` in `leptoskit_native` so theme tokens installed by a host on startup are visible across guest/worker threads.
- Export `lk_theme_install` (C ABI + JNI) in `leptoskit_bridge_ffi` and automatically install bundled `theme.json` during iOS, macOS, and Android host startup before the first guest render.
- Emit and auto-link `leptoskit-theme.css` during web and browser extension builds and write `theme.json` beside `fonts.json` for native builds, eliminating manual Rust token duplication.
