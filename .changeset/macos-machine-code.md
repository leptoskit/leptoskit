---
"leptoskit_cli": minor
---

# Run release macOS apps as machine code

`leptoskit build --platform macos --release` now compiles the guest to machine code for the Mac it builds on, as Android release builds do, and the AppKit host runs that instead of interpreting the wasm. Debug builds still interpret. `leptoskit publish macos` signs the distributed app with `com.apple.security.cs.allow-unsigned-executable-memory`, which the hardened runtime requires before Wasmtime can map the machine code, since Wasmtime has no `MAP_JIT` support for the narrower `allow-jit` entitlement (bytecodealliance/wasmtime#11989). A push-enabled app gets the APNs environment in the same entitlements, as before.
