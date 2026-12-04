---
"leptoskit": minor
"leptoskit_cli": minor
"leptoskit_config": minor
"leptoskit_fmt": minor
"leptoskit_query": minor
"leptoskit_rpc": minor
---

# Switch toolchain to stable Rust and drop `nightly` features

Removes the nightly Rust compiler requirement across the workspace, scaffolds, CI, and formatting:

- Pins `rust-toolchain.toml`, generated app scaffolds, Dockerfiles, and CI workflows to stable Rust `1.98.0` (retaining MSRV `1.95.0` due to `wasm_split_cli_support`'s `if let` match guards and `Atomic*::try_update`).
- Removes unstable-only `rustfmt.toml` options and defaults `[format] rustfmt_toolchain` to `"stable"`.
- Removes the `nightly` Cargo feature from `leptoskit`, `leptoskit_query`, and `leptoskit_rpc`.
