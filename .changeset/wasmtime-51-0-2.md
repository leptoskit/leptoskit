---
"leptoskit_cli": patch
"leptoskit_wasm": patch
---

# `wasmtime` is 51.0.2

`wasmtime` moves from 51.0.1 to 51.0.2, and the 26 crates it ships and compiles with move with it (`cranelift-*`, `pulley-*`, `winch-codegen` and the `wasmtime-*` crates). Wasmtime's runtime runs a native app's guest when the app was compiled ahead of time, and the `leptoskit` CLI's build tools use its compiler. 51.0.1 has three published security advisories: a nested Wasm entry on an async fiber gets a fresh stack limit and lets a guest abort the host (RUSTSEC-2026-0691), Winch's `table.copy`, `table.fill` and `table.init` desynchronise the native stack pointer and can let a guest corrupt host memory (RUSTSEC-2026-0692), and GC on another thread misses Wasm stack roots and corrupts the GC heap, panicking the host (RUSTSEC-2026-0693). 51.0.2 fixes each of them. The patch release changes Wasmtime's internals, not the features leptoskit enables, so nothing in leptoskit's own API changed. Whether any of the advisories was reachable through the way leptoskit uses Wasmtime was not assessed; the update is made because the CLI ships it to users.
