---
"leptoskit_bridge_ffi": minor
"leptoskit_cli": minor
"leptoskit_wasm": patch
---

# Run release Android apps as machine code

`leptoskit native build android --release` (and the other Android targets: `android-x86_64`, Wear OS and Quest) compiles the guest to machine code for the phone, `.leptoskit/<host>/app.cwasm`, with `leptoskit_wasm::package`, and the generated registrant embeds it and creates the app through the new `leptoskit_bridge_ffi::app::create_packaged_with_context`. The host builds with the bridge's new `compiled` feature, which runs that machine code on Wasmtime's runtime. A guest code push delivered after the store build doesn't match the package's fingerprint, so the app interprets it, as it does every guest in a debug build or with a bridge that lacks the feature. `App::packaged` loads a guest the same way from Rust, and app creation logs whether the guest runs as machine code. `WasmHost::packaged` now logs a package from another guest at info rather than as a warning, since code push makes it routine.
