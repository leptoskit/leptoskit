---
"leptoskit_wire": patch
"leptoskit_rpc": patch
"leptoskit_rpc_codegen": minor
"leptoskit_cli": minor
---

# Register `leptoskit_wire` for release and add multi-transport support to generated CLIs and `rpc generate`

- Registered `leptoskit_wire` in `monochange.toml` (lockstep crates.io release group, package declaration, `#![no_std]` Wasm CI matrix, and benchmark lockfile refreshes) and `setup/scripts/clippy.sh`.
- Added `--transport <json|wire|wire+raw|wire+lz4|wire+deflate>` (plus `<PKG>_TRANSPORT` / `LEPTOSKIT_RPC_TRANSPORT` env fallback and the missing `leptoskit_wire` dependency in `Cargo.toml`) to generated `--target cli` crates when binary wire is enabled.
- Added repeatable/comma-delimited `--transport` (e.g. `--transport json,wire`) and `--default-transport` flags to `leptoskit rpc generate`.
- Upgraded `leptoskit_rpc` HTTP `Accept` negotiation to honor RFC 9110 `q=` quality weights and `q=0` exclusions across comma-separated multi-transport headers.
