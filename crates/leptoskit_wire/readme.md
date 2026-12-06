# `leptoskit_wire`

Schema-aware, adaptive columnar binary wire format (`LKW v1`, media type `application/vnd.leptoskit.wire.v1`) for Rust and multi-language RPCs.

## Highlights

- **Zero extra derives**: speaks directly to `serde::Serialize` and `serde::Deserialize` for full Rust ADTs, `Option`, `Result`, tuples, maps, and raw `Vec<u8>`.
- **Automatic columnar SoA**: arrays of 4+ structs transpose into length-delimited per-field columns with $O(n)$ adaptive codec selection (`CONST`, `RLE`, `BITPACK` + Frame-of-Reference, `DELTA`, `DELTA_BITPACK`, `DICT`, `PREFIX`, `XOR_BYTE`, `SCALED_INT`).
- **Two-mode schema handling**: self-describing frames embed a compact `SchemaTable` once per frame (inspectable via `to_json_value`); compiled/cached frames (`SchemaCache`) omit the schema table and verify a 64-bit `xxh3` fingerprint.
- **Zero-dependency multi-language decoding**: tiny stdlib-only decoders for TypeScript, Python, Go, Dart, and Wasm.
