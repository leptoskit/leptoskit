---
"leptoskit": minor
"leptoskit_cli": minor
"leptoskit_native": minor
"leptoskit_wasm": minor
---

# Add DirectHost direct-native runtime and iOS AOT support

- Add `leptoskit_native::DirectHost` (re-exported from `leptoskit::native` and `leptoskit::prelude`) to render portable Rust views directly onto `NativeSurface` without linking `wasmi`, `wasmtime`, or the Wasm wire ABI. Supports reactive signals, bindings, `For`/`Show` regions, `remember` screen state, `direct::viewport()`/`direct::unchanged()`, and `Element::memo` subtree skipping.
- Skip Wasm guest compilation and `app.wasm`/`app.cwasm` bundling in `leptoskit native build` for Linux, Windows, and TUI desktop runners that mount through `DirectHost`.
- Export `leptoskit::wasm` when `leptoskit/compiled-only` is enabled, and configure Wasmtime explicit bounds checks (`signals_based_traps(false)`, zero guard reservation) for `aarch64-apple-ios` and `aarch64-apple-ios-sim` via `leptoskit_wasm::precompile_ios`.
- Add the `screen-direct.*` native benchmark suite to `leptoskit_bench` to compare direct-native execution alongside `wasmi` and `wasmtime` across all native targets (including iOS).
