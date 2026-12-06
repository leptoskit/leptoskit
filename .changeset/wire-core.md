---
"leptoskit_wire": minor
---

Add `leptoskit_wire` (LKW v1), a `#![no_std]` + `alloc` adaptive columnar binary wire format with schema-driven Struct-of-Arrays encoding, typed leaf codecs (const, RLE, bitpack, delta, delta-bitpack, dictionary, scaled float, XOR float, prefix-coded strings), built-in pure-Rust LZ4 block compression, optional deflate/JSON inspection, `SchemaCache`, bounded DoS limits, and regression benchmarks.
