# `leptoskit_wire`

<!-- {=crateBadges|replace:"CRATE_NAME":"leptoskit_wire"} -->

<p align="center">
  <a href="https://crates.io/crates/leptoskit_wire"><img alt="crates.io" src="https://img.shields.io/crates/v/leptoskit_wire.svg"></a>
  <a href="https://docs.rs/leptoskit_wire"><img alt="docs.rs" src="https://docs.rs/leptoskit_wire/badge.svg"></a>
  <a href="https://github.com/leptoskit/leptoskit/actions/workflows/ci.yml"><img alt="CI" src="https://github.com/leptoskit/leptoskit/actions/workflows/ci.yml/badge.svg"></a>
  <a href="https://github.com/leptoskit/leptoskit/blob/main/Cargo.toml"><img alt="MSRV" src="https://img.shields.io/badge/MSRV-1.95.0-blue.svg"></a>
  <a href="https://opensource.org/license/unlicense"><img alt="License: Unlicense" src="https://img.shields.io/badge/license-Unlicense-blue.svg"></a>
</p>

<!-- {/crateBadges} -->

<!-- {=wireSummary} -->

Schema-aware, adaptive columnar binary wire format (`LKW v1`, media type `application/vnd.leptoskit.wire.v1`) for Rust and multi-language RPCs. Works with plain `serde::Serialize` / `Deserialize` types, transposes arrays of 4+ structs into compact per-field columns with automatic codec selection, supports both self-describing and fingerprint-cached schema modes, and decodes cleanly with zero-dependency TypeScript, Python, Go, Dart, and Wasm decoders.

<!-- {/wireSummary} -->

## Highlights

- **Zero extra derives**: speaks directly to `serde::Serialize` and `serde::Deserialize` for full Rust ADTs, `Option`, `Result`, tuples, maps, and raw `Vec<u8>`.
- **Automatic columnar SoA**: arrays of 4+ structs transpose into length-delimited per-field columns with $O(n)$ adaptive codec selection (`CONST`, `RLE`, `BITPACK` + Frame-of-Reference, `DELTA`, `DELTA_BITPACK`, `DICT`, `PREFIX`, `XOR_BYTE`, `SCALED_INT`).
- **Two-mode schema handling**: self-describing frames embed a compact `SchemaTable` once per frame (inspectable via `to_json_value`); compiled/cached frames (`SchemaCache`) omit the schema table and verify a 64-bit `xxh3` fingerprint.
- **Zero-dependency multi-language decoding**: tiny stdlib-only decoders for TypeScript, Python, Go, Dart, and Wasm.
