---
"leptoskit_codepush": patch
"leptoskit_lint": patch
"leptoskit_axum": patch
"leptoskit_cloud": patch
"leptoskit_cli": patch
---

# Speed up verification auditing, crypto, and live checks

Fuses parallel directory walking with per-file auditing in `leptoskit_lint`, adds an ASCII SIMD pre-filter with localized escape decoding, and introduces a zero-allocation Rust lexical `unsafe` counter that skips full `syn` parsing on `unsafe`-only files with automatic fallback. Eliminates intermediate heap allocations across `leptoskit_codepush` Merkle proof verification, manifest digesting, and HTTP receipts, uses zero-copy `HeaderValue` transfer in `leptoskit_axum` and zero-allocation `HashMap` origin lookups in `leptoskit_cloud`, collapses `lk verify live` into two network RTTs, and overlaps local workspace auditing with remote live probes in `lk verify score`.
