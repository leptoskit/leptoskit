---
"leptoskit_docs": minor
---

# Document LKW v1 binary RPC wire transport and add universal WASM codec and benchmark suites

Document simultaneous JSON and LKW v1 columnar binary wire negotiation (`[rpc].transports`, `[rpc].default_transport`, compression modes, per-client SDK selection, and platform behavior) in the RPC wire reference, the Sharing the RPC guide, and `skills/leptoskit/SKILL.md`. Also add the `#![no_std]` universal Rust WASM fallback codec (`benchmarks/wire_wasm/`, ~28.3 KiB brotli / ~32.8 KiB gzip / ~88 KiB raw) and the comparative wire format benchmark suite (`benchmarks/wire/`) comparing LKW v1 against JSON, JSON+Gzip, Protobuf, rkyv, Postcard, Bincode, MessagePack, and CBOR.
