---
"leptoskit": patch
"leptoskit_bridge_ffi": patch
"leptoskit_cli": patch
"leptoskit_wasm": patch
---

# Optional wasmi host feature, cached wasm-opt, fast imports

- Make `wasmi` optional behind the default `interpreted` feature on `leptoskit_wasm` and add `compiled-only` features on `leptoskit` and `leptoskit_bridge_ffi` so precompiled Wasmtime AOT hosts without OTA Wasm fallback can omit `wasmi` (~647 KB / 30% smaller stripped host shared library).
- Cut `leptoskit_wasm` `node_insert` hot-path map lookups from 11 to 4, avoid allocating in `budget::commit_bytes` when no node sets `id` or `aria`, and cache the host `wasmtime::Engine` in a `OnceLock` across precompiled guest loads.
- Add content-addressed caching (`optimize_guest_cached`) for native guest `wasm-opt` runs under `<target_dir>/leptoskit/cache/guest-opt/`.
