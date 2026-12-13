---
"leptoskit_bridge_ffi": minor
"leptoskit_wasm": minor
"leptoskit_reactive": patch
"leptoskit_web": patch
---

# Make heavy host dependencies opt-in and omit `parking_lot` on single-threaded `wasm32`

- **`leptoskit_bridge_ffi`**: Split the `app` feature into `app-core` plus opt-in `updates`, `codepush-http`, `dev-reload`, `rive`, `detailed-errors`, and `wat` features. Existing callers enabling `features = ["app"]` keep identical behavior, while slim native hosts can enable `app-core` (and combine it with `async-host` or `compiled`) without pulling in `leptoskit_codepush`, `ureq`/`rustls`, the native C++ Rive runtime, `wasmi/wat`, or `serde_path_to_error`. Disabled `lk_updates_*`, `lk_bundle_entry`, and `lk_dev_*` C ABI functions still export stubs returning clear diagnostics so Swift and Kotlin hosts link unchanged.
- **`leptoskit_wasm`**: Gate `serde_path_to_error` (`detailed-errors`) and `wasmi/wat` (`wat`) behind default features so callers using `default-features = false` can omit both in release hosts that only load binary `.wasm` guests.
- **`leptoskit_reactive` and `leptoskit_web`**: Scope `parking_lot` to non-single-threaded-`wasm32` targets and use a lightweight `std::sync::Mutex` wrapper on single-threaded `wasm32`, removing `parking_lot` and its transitive crates from single-threaded Wasm guest and browser builds.
