---
"leptoskit_wasm": minor
---

# Run a guest compiled when the app is built, on Wasmtime

With the new `compiled` feature, `WasmHost::from_precompiled` runs a guest that `precompile` (the `precompile` feature, for build tools) compiled to machine code for the app's target, on Wasmtime's runtime instead of the wasmi interpreter. It links the same imports and keeps the same resource limits and fuel metering; `WasmHost::engine` says which engine runs a host. In the native benchmark's screen, a compiled guest costs 41–52% fewer host instructions than an interpreted one for scrolling, ticking, and creating cards, and 70% fewer for first showing the feed.

The interpreter stays the default, and the only engine where executable memory is forbidden (iOS) and for guests fetched by code push. Wasmtime refuses a precompiled guest built by another version, with other settings, or for CPU features the device lacks, with `WasmError::Compile`; load the guest's wasm with `WasmHost::new` then. On Android, compiled guests check memory bounds explicitly rather than with fault handlers. The compiled engine carries no garbage collector, so it refuses modules that use `externref`, and it charges a memory or table growth one unit of fuel whatever its size; the resource limits bound growth on both engines. With `precompile`, `LEPTOSKIT_WASM_ENGINE=compiled` runs every host on the compiled engine, so a test suite can cover both.
