---
"leptoskit_cli": minor
---

# Run the DevTools debugger as a standalone desktop app

The DevTools interface in `devtools/` now builds and runs natively on Linux (GTK 4) and macOS (AppKit) in addition to the browser hub page and browser DevTools panel.

- Added `linux` and `macos` desktop platforms to `devtools/leptoskit.toml` with host runners in `devtools/linux/` and `devtools/macos/` and the `http` and `store` runtime plugins.
- Added a native guest transport in `devtools/src/hub.rs` using `leptoskit_plugin_http` to call `GET /api/hub`, `GET /api/sessions`, `GET /api/sessions/{id}`, and `POST /api/sessions/{id}/commands`, polling `/api/sessions` and the selected session (every 500 ms while visible when lifecycle is reported, paused while hidden; every 1 s otherwise) and applying results through the same `Model`/`store` paths as the browser interface.
- Added a desktop connect screen (`ConnectScreen`) with a validated hub address field defaulting to `http://127.0.0.1:7340` (remembered across launches via `leptoskit_plugin_store`), connection status, and instructions to start a hub with `leptoskit dev`.
