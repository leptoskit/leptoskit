---
leptoskit_cli: minor
---

# Build phase timings and Linux fast linker support

`leptoskit build --timings` and `leptoskit dev --timings` print a per-phase
timing breakdown covering codegen, parallel server and Wasm client compiles,
`wasm-bindgen`/`wasm-opt`, assets, and precompression. On Linux, host builds
automatically use `mold` or `lld` when installed on `PATH` unless the workspace
already configures a linker or `LEPTOSKIT_LINKER=default` is set.
