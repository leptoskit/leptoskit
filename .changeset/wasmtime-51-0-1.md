---
"leptoskit_cli": patch
"leptoskit_wasm": patch
---

# `wasmtime` is 51.0.1

`wasmtime` moves from 51.0.0 to 51.0.1, and the 26 crates it ships and compiles with move with it (`cranelift-*`, `pulley-*`, `winch-codegen` and the `wasmtime-*` crates). Wasmtime's runtime runs a native app's guest when the app was compiled ahead of time, and the `leptoskit` CLI's build tools use its compiler. 51.0.0 has 13 published security advisories, ranging from a guest crashing its host to a guest using far more time than its fuel allows, and 51.0.1 fixes each of them. The patch release changes Wasmtime's internals, not the features leptoskit enables, so nothing in leptoskit's own API changed. Whether any of the advisories was reachable through the way leptoskit uses Wasmtime was not assessed; the update is made because the CLI ships it to users.
